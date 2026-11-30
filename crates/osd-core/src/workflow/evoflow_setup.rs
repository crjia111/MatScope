//! Explicit installation of the complete pinned SDK into a private environment.

use super::evoflow::{EvoFlowScheduler, Health, ENGINE, PACKAGE_VERSION, SOURCE_REVISION};
pub use super::python_bridge::DriverStatus;
use crate::env::Env;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const ARCHIVE_BYTES: u64 = 203_843_669;
const ARCHIVE_SHA256: &str = "2e87403aed09a28b3ad16ab607728b61296dbf77fd55d2607e507cf6df1be33c";
const SOURCE_URL: &str =
    "https://codeload.github.com/EvovexAI/EvoFlow/zip/394cf42e52d1ddb4e5ee2c2b9a57057068e0dd0c";
static INSTALLATIONS: OnceLock<Mutex<HashMap<PathBuf, DriverStatus>>> = OnceLock::new();

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ActiveInstallation {
    schema_version: u32,
    source_revision: String,
    archive_sha256: String,
    generation: String,
}

fn report(state: &str, phase: &str, error: Option<String>) -> DriverStatus {
    DriverStatus {
        schema_version: 1,
        engine: ENGINE.into(),
        source_revision: SOURCE_REVISION.into(),
        ready: false,
        error,
        installation_state: state.into(),
        installation_phase: phase.into(),
        downloaded_bytes: None,
        total_bytes: None,
        package_name: None,
        package_version: None,
        python_version: None,
        whole_sdk_import: false,
    }
}

fn healthy(health: Health) -> DriverStatus {
    let mut report = report("ready", "ready", None);
    report.ready = true;
    report.package_name = Some(health.package_name);
    report.package_version = Some(health.package_version);
    report.python_version = Some(health.python_version);
    report.whole_sdk_import = health.whole_sdk_import;
    report
}

fn cache(env: &Env) -> PathBuf {
    env.data_dir().join("runtime/evoflow")
}

fn jobs() -> &'static Mutex<HashMap<PathBuf, DriverStatus>> {
    INSTALLATIONS.get_or_init(Mutex::default)
}

fn update(directory: &Path, report: DriverStatus) {
    if let Ok(mut jobs) = jobs().lock() {
        jobs.insert(directory.to_path_buf(), report.clone());
    }
    if let Ok(contents) = serde_json::to_string(&report) {
        let path = directory.join("installation-status.json");
        let _ = crate::runtime::write_atomic(&path, &contents);
        crate::runtime::tighten_private(&path);
    }
}

fn phase(directory: &Path, phase: &str) {
    update(directory, report("installing", phase, None));
}

pub fn status(env: &Env) -> DriverStatus {
    let directory = cache(env);
    if let Some(running) = jobs()
        .lock()
        .ok()
        .and_then(|jobs| jobs.get(&directory).cloned())
        .filter(|report| report.installation_state == "installing")
    {
        return running;
    }
    match EvoFlowScheduler::from_env(env) {
        Ok(driver) if !driver.is_warm() => warm_in_background(env, driver),
        Ok(driver) => match driver.health() {
            Ok(health) => healthy(health),
            Err(error) => report("failed", "healthCheck", Some(error)),
        },
        Err(error) => {
            if let Some(previous) = read_status(&directory) {
                if previous.installation_state == "failed" {
                    return previous;
                }
                if previous.installation_state == "installing" {
                    let lock_path = directory.join("install.lock");
                    if reject_path_chain(&lock_path).is_ok() {
                        if let Ok(lock) = OpenOptions::new().read(true).write(true).open(lock_path)
                        {
                            if lock.try_lock().is_err() {
                                return previous;
                            }
                        }
                    }
                    return report(
                        "failed",
                        "interrupted",
                        Some("EvoFlow installation was interrupted; retry installation".into()),
                    );
                }
            }
            report("not_installed", "unavailable", Some(error))
        }
    }
}

fn warm_in_background(env: &Env, driver: EvoFlowScheduler) -> DriverStatus {
    let directory = cache(env);
    let warming = report("installing", "warmingSdk", None);
    if let Ok(mut jobs) = jobs().lock() {
        if let Some(current) = jobs
            .get(&directory)
            .filter(|report| report.installation_state == "installing")
        {
            return current.clone();
        }
        jobs.insert(directory.clone(), warming.clone());
    } else {
        return report(
            "failed",
            "warmingSdk",
            Some("EvoFlow warmup state is unavailable".into()),
        );
    }
    update(&directory, warming.clone());
    std::thread::spawn(move || {
        let result = driver
            .warm_health()
            .map(healthy)
            .unwrap_or_else(|error| report("failed", "warmingSdk", Some(error)));
        update(&directory, result);
    });
    warming
}

fn read_status(directory: &Path) -> Option<DriverStatus> {
    let path = directory.join("installation-status.json");
    reject_path_chain(&path).ok()?;
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() > 16_384 {
        return None;
    }
    let status: DriverStatus = serde_json::from_slice(&bytes).ok()?;
    (status.schema_version == 1 && status.source_revision == SOURCE_REVISION).then_some(status)
}

/// A generation never moves after venv creation, so absolute Python script
/// paths stay valid. Only the activation pointer changes after SDK validation.
pub fn active_paths(env: &Env) -> Result<(PathBuf, PathBuf), String> {
    let directory = cache(env);
    let path = directory.join("active.json");
    reject_path_chain(&path)?;
    let bytes = std::fs::read(&path)
        .map_err(|_| "Install the complete EvoFlow SDK in Workflow settings")?;
    if bytes.len() > 16_384 {
        return Err("Invalid EvoFlow installation metadata".into());
    }
    let active: ActiveInstallation =
        serde_json::from_slice(&bytes).map_err(|_| "Invalid EvoFlow installation metadata")?;
    validate_active(&active)?;
    let generation = directory.join(&active.generation);
    let source = generation.join("source");
    let python = venv_python(&generation.join("venv"));
    reject_path_chain(&source)?;
    reject_python_link(&python, &directory)?;
    if !source
        .join("backend/packages/harness/pyproject.toml")
        .is_file()
        || !python.is_file()
    {
        return Err("The complete EvoFlow SDK installation is unavailable".into());
    }
    Ok((source, python))
}

fn validate_active(active: &ActiveInstallation) -> Result<(), String> {
    if active.schema_version != 1
        || active.source_revision != SOURCE_REVISION
        || active.archive_sha256 != ARCHIVE_SHA256
        || !active.generation.starts_with("sdk-")
        || active.generation.len() != 28
        || !active.generation[4..]
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
        || Path::new(&active.generation)
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err("EvoFlow installation does not match its pinned full SDK".into());
    }
    Ok(())
}

fn reject_path_chain(path: &Path) -> Result<(), String> {
    for parent in path.ancestors() {
        crate::agent_config::reject_link(parent)?;
    }
    Ok(())
}

// Python venv executables are symlinks on Unix. Permit only a resolved target
// inside this application-owned cache, while rejecting linked parent folders.
fn reject_python_link(python: &Path, directory: &Path) -> Result<(), String> {
    if let Some(parent) = python.parent() {
        reject_path_chain(parent)?;
    }
    let target = python
        .canonicalize()
        .map_err(|_| "The EvoFlow Python environment is unavailable")?;
    let root = directory
        .canonicalize()
        .map_err(|_| "The EvoFlow cache is unavailable")?;
    if !target.starts_with(root) {
        return Err("EvoFlow Python escaped its private installation".into());
    }
    Ok(())
}

fn venv_python(directory: &Path) -> PathBuf {
    directory.join(if cfg!(windows) {
        "Scripts/python.exe"
    } else {
        "bin/python"
    })
}

fn uv() -> Result<PathBuf, String> {
    let path = std::env::var_os("SCIMESH_EVOFLOW_UV")
        .map(PathBuf::from)
        .or_else(|| crate::which::find_on_path("uv", Some(&crate::runtime::enriched_path())))
        .ok_or("Install uv or configure SCIMESH_EVOFLOW_UV to install the private EvoFlow SDK")?;
    if !path.is_file() {
        return Err("The configured uv executable is unavailable".into());
    }
    Ok(path)
}

/// The explicit owner action starts a background job and immediately returns
/// progress. Global Python packages and externally managed checkouts stay intact.
pub fn install(env: &Env) -> Result<DriverStatus, String> {
    if std::env::var_os("EVOFLOW_SOURCE_DIR").is_some() {
        return Err("EVOFLOW_SOURCE_DIR is externally managed; configure its complete SDK environment or remove the override before private installation".into());
    }
    let directory = cache(env);
    if let Some(running) = jobs()
        .lock()
        .map_err(|_| "EvoFlow installation state is unavailable")?
        .get(&directory)
        .filter(|report| report.installation_state == "installing")
        .cloned()
    {
        return Ok(running);
    }
    if let Ok(driver) = EvoFlowScheduler::from_env(env) {
        if !driver.is_warm() {
            return Ok(warm_in_background(env, driver));
        }
        if let Ok(health) = driver.health() {
            return Ok(healthy(health));
        }
    }
    let installer = uv()?;
    reject_path_chain(&directory)?;
    std::fs::create_dir_all(&directory)
        .map_err(|_| "Could not create the private EvoFlow cache")?;
    crate::runtime::tighten_private(&directory);
    let lock_path = directory.join("install.lock");
    crate::agent_config::reject_link(&lock_path)?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)
        .map_err(|_| "Could not open the EvoFlow installation lock")?;
    lock.try_lock()
        .map_err(|_| "EvoFlow installation is already running in another process")?;
    crate::runtime::tighten_private(&lock_path);
    let initial = report("installing", "preparing", None);
    update(&directory, initial.clone());
    let env = env.clone();
    std::thread::spawn(move || {
        let _lock = lock;
        let outcome = install_private(&env, &directory, &installer)
            .map(healthy)
            .unwrap_or_else(|error| report("failed", "failed", Some(error)));
        update(&directory, outcome);
    });
    Ok(initial)
}

fn download(env: &Env, directory: &Path, target: &Path) -> Result<(), String> {
    phase(directory, "downloadingSource");
    let cached = directory.join(format!("source-{SOURCE_REVISION}.zip"));
    reject_path_chain(&cached)?;
    if cached.is_file() && verify_archive(&cached).is_ok() {
        std::fs::copy(&cached, target).map_err(|_| "Could not stage the cached EvoFlow archive")?;
        crate::runtime::tighten_private(target);
        return Ok(());
    }
    let builder = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(600))
        .user_agent(format!("matscope/{}", env.version()));
    let builder = match crate::runtime::sidecar_proxy(env) {
        Some(proxy) => {
            builder.proxy(reqwest::Proxy::all(proxy).map_err(|_| "The download proxy is invalid")?)
        }
        None => builder.no_proxy(),
    };
    let mut response = builder
        .build()
        .map_err(|_| "Could not prepare the EvoFlow download")?
        .get(SOURCE_URL)
        .send()
        .and_then(|response| response.error_for_status())
        .map_err(|_| {
            "Could not download the pinned complete EvoFlow source; check the network or proxy"
        })?;
    if response
        .content_length()
        .is_some_and(|length| length != ARCHIVE_BYTES)
    {
        return Err("EvoFlow archive size does not match the pinned source".into());
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)
        .map_err(|_| "Could not stage the complete EvoFlow archive")?;
    crate::runtime::tighten_private(target);
    let mut digest = Sha256::new();
    let mut downloaded = 0u64;
    let mut buffer = [0u8; 65_536];
    let mut previous_progress = 0;
    loop {
        let count = response
            .read(&mut buffer)
            .map_err(|_| "EvoFlow source download was interrupted")?;
        if count == 0 {
            break;
        }
        downloaded += count as u64;
        if downloaded > ARCHIVE_BYTES {
            return Err("EvoFlow source archive exceeded its pinned size".into());
        }
        digest.update(&buffer[..count]);
        file.write_all(&buffer[..count])
            .map_err(|_| "Could not persist the EvoFlow source archive")?;
        if downloaded - previous_progress >= 4_194_304 {
            let mut progress = report("installing", "downloadingSource", None);
            progress.downloaded_bytes = Some(downloaded);
            progress.total_bytes = Some(ARCHIVE_BYTES);
            update(directory, progress);
            previous_progress = downloaded;
        }
    }
    file.sync_all()
        .map_err(|_| "Could not persist the EvoFlow source archive")?;
    if downloaded != ARCHIVE_BYTES || format!("{:x}", digest.finalize()) != ARCHIVE_SHA256 {
        return Err("Complete EvoFlow source does not match its pinned archive checksum".into());
    }
    let staged_cache = directory.join(format!(
        ".source-cache-{}.zip",
        crate::runtime::random_hex(12)
    ));
    std::fs::copy(target, &staged_cache)
        .map_err(|_| "Could not preserve the verified EvoFlow archive")?;
    crate::runtime::tighten_private(&staged_cache);
    std::fs::rename(staged_cache, cached)
        .map_err(|_| "Could not activate the verified EvoFlow source cache")?;
    Ok(())
}

fn verify_archive(path: &Path) -> Result<(), String> {
    let mut file =
        std::fs::File::open(path).map_err(|_| "Could not read the cached EvoFlow archive")?;
    if file
        .metadata()
        .map_err(|_| "Could not inspect the cached EvoFlow archive")?
        .len()
        != ARCHIVE_BYTES
    {
        return Err("Cached EvoFlow source has an invalid size".into());
    }
    let mut digest = Sha256::new();
    let mut buffer = [0u8; 65_536];
    loop {
        let count = file
            .read(&mut buffer)
            .map_err(|_| "Could not verify the cached EvoFlow archive")?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
    }
    if format!("{:x}", digest.finalize()) != ARCHIVE_SHA256 {
        return Err("Cached EvoFlow source checksum is invalid".into());
    }
    Ok(())
}

fn command(command: &mut Command, timeout: Duration, error: &str) -> Result<(), String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| format!("{error}: could not start the installation process"))?;
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child
            .try_wait()
            .map_err(|_| "Could not inspect the EvoFlow installation process")?
        {
            return if status.success() {
                Ok(())
            } else {
                Err(format!("{error}; no installation was activated"))
            };
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "{error}: installation process timed out; retry installation"
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn uv_command(program: &Path, directory: &Path, env: &Env) -> Command {
    let mut command = crate::runtime::quiet_command(program);
    command
        .env("UV_PYTHON_INSTALL_DIR", directory.join("python"))
        .env(
            "UV_CACHE_DIR",
            std::env::var_os("SCIMESH_EVOFLOW_UV_CACHE_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| directory.join("uv-cache")),
        )
        .env("PYTHONNOUSERSITE", "1")
        .env("PYTHONUTF8", "1")
        .arg("--no-config");
    if let Some(proxy) = crate::runtime::sidecar_proxy(env) {
        command.env("HTTP_PROXY", &proxy).env("HTTPS_PROXY", proxy);
    }
    command
}

fn install_private(env: &Env, directory: &Path, installer: &Path) -> Result<Health, String> {
    let generation_name = format!("sdk-{}", crate::runtime::random_hex(12));
    let generation = directory.join(&generation_name);
    std::fs::create_dir(&generation).map_err(|_| "Could not stage the private EvoFlow SDK")?;
    crate::runtime::tighten_private(&generation);
    let archive = generation.join("source.zip");
    download(env, directory, &archive)?;
    phase(directory, "installingPython");
    let venv = generation.join("venv");
    command(
        uv_command(installer, directory, env)
            .arg("venv")
            .arg("--python")
            .arg("3.12")
            .arg("--managed-python")
            .arg(&venv),
        Duration::from_secs(600),
        "Could not install private CPython 3.12 and its environment",
    )?;
    let python = venv_python(&venv);
    phase(directory, "extractingSource");
    let source = generation.join("source");
    command(
        crate::runtime::quiet_command(&python)
            .arg("-I")
            .arg("-c")
            .arg(EXTRACT_ARCHIVE)
            .arg(&archive)
            .arg(&source)
            .arg(format!("EvoFlow-{SOURCE_REVISION}")),
        Duration::from_secs(300),
        "Could not safely extract the complete EvoFlow source",
    )?;
    phase(directory, "installingDependencies");
    command(
        uv_command(installer, directory, env)
            .env("UV_PROJECT_ENVIRONMENT", &venv)
            .arg("sync")
            .arg("--frozen")
            .arg("--no-dev")
            .arg("--package")
            .arg("evoflow-harness")
            .arg("--project")
            .arg(source.join("backend"))
            .arg("--python")
            .arg(&python)
            .arg("--no-python-downloads"),
        Duration::from_secs(1_800),
        "Could not install the complete evoflow-harness dependencies from its pinned uv.lock",
    )?;
    phase(directory, "checkingSdk");
    command(
        uv_command(installer, directory, env)
            .arg("pip")
            .arg("check")
            .arg("--python")
            .arg(&python),
        Duration::from_secs(30),
        "Installed EvoFlow dependencies are incompatible",
    )?;
    let health = EvoFlowScheduler::with_paths(
        python,
        EvoFlowScheduler::bridge_path(env)?,
        source,
        Duration::from_secs(30),
    )?
    .with_state(env.data_dir().join("workflows/evoflow-runtime"))
    .warm_health()?;
    if health.package_version != PACKAGE_VERSION {
        return Err("Installed EvoFlow package version is not pinned".into());
    }
    phase(directory, "activating");
    let pointer = ActiveInstallation {
        schema_version: 1,
        source_revision: SOURCE_REVISION.into(),
        archive_sha256: ARCHIVE_SHA256.into(),
        generation: generation_name,
    };
    let path = directory.join("active.json");
    crate::runtime::write_atomic(
        &path,
        &serde_json::to_string(&pointer).map_err(|_| "Could not encode SDK metadata")?,
    )
    .map_err(|_| "Could not activate the complete verified EvoFlow SDK")?;
    crate::runtime::tighten_private(&path);
    // Retain immutable generations after failed or interrupted installation.
    // Activation alone changes the environment used by the application.
    Ok(health)
}

const EXTRACT_ARCHIVE: &str = r#"
import os, pathlib, shutil, stat, sys, zipfile
archive, destination, prefix = sys.argv[1:]
root = pathlib.Path(destination)
root.mkdir()
seen = set()
total = 0
with zipfile.ZipFile(archive) as package:
    entries = package.infolist()
    if len(entries) > 100000:
        raise ValueError('Too many archive entries')
    for entry in entries:
        name = entry.filename
        if '\\' in name or ':' in name or '\x00' in name:
            raise ValueError('Invalid archive path')
        parts = pathlib.PurePosixPath(name).parts
        if not parts or parts[0] != prefix or any(part in ('.', '..', '') for part in parts):
            raise ValueError('Archive path escaped the pinned root')
        if len(parts) == 1:
            continue
        relative = pathlib.Path(*parts[1:])
        key = str(relative).casefold() if os.name == 'nt' else str(relative)
        if key in seen or stat.S_ISLNK(entry.external_attr >> 16):
            raise ValueError('Duplicate or linked archive path')
        seen.add(key)
        total += entry.file_size
        if entry.file_size > 250000000 or total > 2500000000:
            raise ValueError('Archive expanded beyond its limit')
        target = root / relative
        if entry.is_dir():
            target.mkdir(parents=True, exist_ok=True)
        else:
            target.parent.mkdir(parents=True, exist_ok=True)
            with package.open(entry) as source, target.open('xb') as output:
                shutil.copyfileobj(source, output, 65536)
if not (root / 'backend/packages/harness/pyproject.toml').is_file() or not (root / 'LICENSE').is_file():
    raise ValueError('Incomplete EvoFlow source archive')
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activation_cannot_escape_the_private_cache_or_change_the_pin() {
        let mut active = ActiveInstallation {
            schema_version: 1,
            source_revision: SOURCE_REVISION.into(),
            archive_sha256: ARCHIVE_SHA256.into(),
            generation: "sdk-0123456789abcdef01234567".into(),
        };
        assert!(validate_active(&active).is_ok());
        for generation in [
            "../outside",
            "sdk-../outside",
            "C:/outside",
            "sdk-0123456789abcdef0123456z",
        ] {
            active.generation = generation.into();
            assert!(validate_active(&active).is_err());
        }
        active.generation = "sdk-0123456789abcdef01234567".into();
        active.archive_sha256 = "unverified".into();
        assert!(validate_active(&active).is_err());
    }

    #[test]
    fn status_reports_unavailable_sdk_without_installing_it() {
        let root = std::env::temp_dir().join(format!(
            "matscope-evoflow-status-{}",
            crate::runtime::random_hex(12)
        ));
        let env = Env::new(root.clone(), root.join("resources"), None, "test".into());
        let report = status(&env);
        assert_eq!(report.engine, ENGINE);
        assert!(!report.ready);
        assert!(report.error.is_some());
        assert!(!root.exists());
    }

    #[test]
    #[ignore = "requires uv and a complete cached EvoFlow archive; installs the real SDK"]
    fn complete_sdk_installer_api_activates_only_verified_sdk_and_is_idempotent() {
        let root = PathBuf::from(
            std::env::var_os("SCIMESH_EVOFLOW_INSTALL_VERIFY_ROOT")
                .expect("isolated installer root"),
        );
        let resources = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime");
        let env = Env::new(root.clone(), resources, None, "installer-verifier".into());
        assert!(std::env::var_os("EVOFLOW_SOURCE_DIR").is_none());
        let directory = cache(&env);
        assert!(!directory.join("active.json").exists());
        verify_archive(&directory.join(format!("source-{SOURCE_REVISION}.zip"))).unwrap();
        let first =
            crate::workflow_runtime::api(&env, None, "installEngine", serde_json::Value::Null)
                .unwrap();
        assert_eq!(first["installationState"], "installing");
        assert_eq!(first["ready"], false);
        let in_progress =
            crate::workflow_runtime::api(&env, None, "installEngine", serde_json::Value::Null)
                .unwrap();
        assert_eq!(in_progress["installationState"], "installing");
        let deadline = Instant::now() + Duration::from_secs(1_800);
        let mut previous_phase = String::new();
        loop {
            let value =
                crate::workflow_runtime::api(&env, None, "engineStatus", serde_json::Value::Null)
                    .unwrap();
            let phase = value["installationPhase"].as_str().unwrap();
            if phase != previous_phase {
                println!("Installer phase: {phase}");
                previous_phase = phase.into();
            }
            if value["installationState"] == "failed" {
                panic!("Real SDK installation failed: {}", value["error"]);
            }
            if value["ready"] == true {
                assert_eq!(value["packageName"], "evoflow-harness");
                assert_eq!(value["packageVersion"], PACKAGE_VERSION);
                assert_eq!(value["wholeSdkImport"], true);
                assert!(value["pythonVersion"]
                    .as_str()
                    .unwrap()
                    .starts_with("3.12."));
                break;
            }
            assert!(Instant::now() < deadline, "Installer deadline exceeded");
            std::thread::sleep(Duration::from_secs(1));
        }
        let active_before = std::fs::read(directory.join("active.json")).unwrap();
        let (source, python) = active_paths(&env).unwrap();
        assert!(source.starts_with(&directory));
        assert!(python.starts_with(&directory));
        assert_eq!(
            EvoFlowScheduler::from_env(&env)
                .unwrap()
                .health()
                .unwrap()
                .package_version,
            PACKAGE_VERSION
        );
        let repeated =
            crate::workflow_runtime::api(&env, None, "installEngine", serde_json::Value::Null)
                .unwrap();
        assert_eq!(repeated["installationState"], "ready");
        assert_eq!(
            std::fs::read(directory.join("active.json")).unwrap(),
            active_before
        );
        assert_eq!(
            std::fs::read_dir(&directory)
                .unwrap()
                .filter_map(Result::ok)
                .filter(|entry| entry.file_name().to_string_lossy().starts_with("sdk-"))
                .count(),
            1
        );
        println!("PASS: real installEngine API activated a complete locked SDK, reported full health, and reused the same generation on reinstall");
    }

    #[test]
    #[ignore = "requires an actual complete SDK installation from the installer verifier"]
    fn installed_sdk_status_warms_once_in_background_after_process_restart() {
        let root = PathBuf::from(
            std::env::var_os("SCIMESH_EVOFLOW_INSTALL_VERIFY_ROOT")
                .expect("actual installation root"),
        );
        let resources = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime");
        let env = Env::new(root.clone(), resources, None, "warmup-verifier".into());
        let active_before = std::fs::read(cache(&env).join("active.json")).unwrap();
        let first = status(&env);
        assert_eq!(first.installation_state, "installing");
        assert_eq!(first.installation_phase, "warmingSdk");
        let second = status(&env);
        assert_eq!(second.installation_phase, "warmingSdk");
        let deadline = Instant::now() + Duration::from_secs(180);
        loop {
            let status = status(&env);
            assert!(
                status.installation_state != "failed",
                "SDK warmup failed: {:?}",
                status.error
            );
            if status.ready {
                assert!(status.whole_sdk_import);
                assert_eq!(status.package_version.as_deref(), Some(PACKAGE_VERSION));
                break;
            }
            assert!(Instant::now() < deadline, "SDK warmup deadline exceeded");
            std::thread::sleep(Duration::from_secs(1));
        }
        assert_eq!(
            std::fs::read(cache(&env).join("active.json")).unwrap(),
            active_before
        );
        assert_eq!(install(&env).unwrap().installation_state, "ready");
        println!("PASS: a restarted process reports warmingSdk immediately, completes one actual SDK warmup, and preserves the installed generation");
    }
}
