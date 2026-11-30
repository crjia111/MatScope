//! Explicit private installation of the pinned LangGraph runtime via `uv`.

use super::langgraph::{
    validate_health, LangGraphScheduler, ENGINE, PACKAGE_VERSION, SOURCE_REVISION,
};
use super::python_bridge::{
    reject_path_chain, reject_python_link, run_command, uv_binary, uv_command, venv_python,
    DriverStatus, Health,
};
use crate::env::Env;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::OpenOptions;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

static INSTALLATIONS: OnceLock<Mutex<HashMap<PathBuf, DriverStatus>>> = OnceLock::new();

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ActiveInstallation {
    schema_version: u32,
    source_revision: String,
    lock_sha256: String,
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
    let mut status = report("ready", "ready", None);
    status.ready = true;
    status.package_name = Some(health.package_name);
    status.package_version = Some(health.package_version);
    status.python_version = Some(health.python_version);
    status.whole_sdk_import = health.whole_sdk_import;
    status
}

fn cache(env: &Env) -> PathBuf {
    env.data_dir().join("runtime/langgraph")
}

fn jobs() -> &'static Mutex<HashMap<PathBuf, DriverStatus>> {
    INSTALLATIONS.get_or_init(Mutex::default)
}

fn update(directory: &Path, status: DriverStatus) {
    if let Ok(mut jobs) = jobs().lock() {
        jobs.insert(directory.to_path_buf(), status.clone());
    }
    if let Ok(contents) = serde_json::to_string(&status) {
        let path = directory.join("installation-status.json");
        let _ = crate::runtime::write_atomic(&path, &contents);
        crate::runtime::tighten_private(&path);
    }
}

fn phase(directory: &Path, phase_name: &str) {
    update(directory, report("installing", phase_name, None));
}

fn manifest_dir(env: &Env) -> Result<PathBuf, String> {
    env.resource("workflow/langgraph")
        .filter(|dir| dir.join("pyproject.toml").is_file() && dir.join("uv.lock").is_file())
        .ok_or_else(|| "LangGraph runtime lockfile is not installed".into())
}

fn lock_sha256(lock_path: &Path) -> Result<String, String> {
    reject_path_chain(lock_path)?;
    let bytes = std::fs::read(lock_path)
        .map_err(|_| "Could not read the LangGraph uv.lock manifest")?;
    Ok(format!("{:x}", Sha256::digest(&bytes)))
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
    match LangGraphScheduler::from_env(env) {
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
                        Some("LangGraph installation was interrupted; retry installation".into()),
                    );
                }
            }
            report("not_installed", "unavailable", Some(error))
        }
    }
}

fn warm_in_background(env: &Env, driver: LangGraphScheduler) -> DriverStatus {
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
            Some("LangGraph warmup state is unavailable".into()),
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

pub fn active_python(env: &Env) -> Result<PathBuf, String> {
    let directory = cache(env);
    let path = directory.join("active.json");
    reject_path_chain(&path)?;
    let bytes = std::fs::read(&path)
        .map_err(|_| "Install the LangGraph workflow runtime in Workflows")?;
    if bytes.len() > 16_384 {
        return Err("Invalid LangGraph installation metadata".into());
    }
    let active: ActiveInstallation =
        serde_json::from_slice(&bytes).map_err(|_| "Invalid LangGraph installation metadata")?;
    let expected_lock = manifest_dir(env).and_then(|dir| lock_sha256(&dir.join("uv.lock")))?;
    if active.schema_version != 1
        || active.source_revision != SOURCE_REVISION
        || active.lock_sha256 != expected_lock
        || !active.generation.starts_with("lg-")
        || active.generation.len() != 27
        || !active.generation[3..]
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
        || Path::new(&active.generation)
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err("LangGraph installation does not match its pinned lockfile".into());
    }
    let generation = directory.join(&active.generation);
    let python = venv_python(&generation.join("venv"));
    reject_python_link(&python, &directory, "LangGraph")?;
    if !python.is_file() {
        return Err("The LangGraph Python environment is unavailable".into());
    }
    Ok(python)
}

pub fn install(env: &Env) -> Result<DriverStatus, String> {
    let directory = cache(env);
    if let Some(running) = jobs()
        .lock()
        .map_err(|_| "LangGraph installation state is unavailable")?
        .get(&directory)
        .filter(|report| report.installation_state == "installing")
        .cloned()
    {
        return Ok(running);
    }
    if let Ok(driver) = LangGraphScheduler::from_env(env) {
        if !driver.is_warm() {
            return Ok(warm_in_background(env, driver));
        }
        if let Ok(health) = driver.health() {
            return Ok(healthy(health));
        }
    }
    let installer = uv_binary("SCIMESH_LANGGRAPH_UV", "LangGraph")?;
    let manifest = manifest_dir(env)?;
    let lock_hash = lock_sha256(&manifest.join("uv.lock"))?;
    reject_path_chain(&directory)?;
    std::fs::create_dir_all(&directory)
        .map_err(|_| "Could not create the private LangGraph cache")?;
    crate::runtime::tighten_private(&directory);
    let lock_path = directory.join("install.lock");
    crate::agent_config::reject_link(&lock_path)?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)
        .map_err(|_| "Could not open the LangGraph installation lock")?;
    lock.try_lock()
        .map_err(|_| "LangGraph installation is already running in another process")?;
    crate::runtime::tighten_private(&lock_path);
    let initial = report("installing", "preparing", None);
    update(&directory, initial.clone());
    let env = env.clone();
    std::thread::spawn(move || {
        let _lock = lock;
        let outcome = install_private(&env, &directory, &installer, &manifest, &lock_hash)
            .map(healthy)
            .unwrap_or_else(|error| report("failed", "failed", Some(error)));
        update(&directory, outcome);
    });
    Ok(initial)
}

fn install_private(
    env: &Env,
    directory: &Path,
    installer: &Path,
    manifest: &Path,
    lock_hash: &str,
) -> Result<Health, String> {
    let generation_name = format!("lg-{}", crate::runtime::random_hex(12));
    let generation = directory.join(&generation_name);
    std::fs::create_dir(&generation).map_err(|_| "Could not stage the private LangGraph runtime")?;
    crate::runtime::tighten_private(&generation);

    phase(directory, "installingPython");
    let venv = generation.join("venv");
    run_command(
        uv_command(installer, directory, env, "SCIMESH_LANGGRAPH_UV_CACHE_DIR")
            .arg("venv")
            .arg("--python")
            .arg("3.12")
            .arg("--managed-python")
            .arg(&venv),
        Duration::from_secs(600),
        "Could not install private CPython 3.12 for LangGraph",
    )?;

    let project = generation.join("project");
    std::fs::create_dir(&project).map_err(|_| "Could not stage LangGraph project manifest")?;
    std::fs::copy(manifest.join("pyproject.toml"), project.join("pyproject.toml"))
        .map_err(|_| "Could not stage LangGraph pyproject.toml")?;
    std::fs::copy(manifest.join("uv.lock"), project.join("uv.lock"))
        .map_err(|_| "Could not stage LangGraph uv.lock")?;

    let python = venv_python(&venv);
    phase(directory, "installingDependencies");
    run_command(
        uv_command(installer, directory, env, "SCIMESH_LANGGRAPH_UV_CACHE_DIR")
            .env("UV_PROJECT_ENVIRONMENT", &venv)
            .arg("sync")
            .arg("--frozen")
            .arg("--no-dev")
            .arg("--project")
            .arg(&project)
            .arg("--python")
            .arg(&python)
            .arg("--no-python-downloads"),
        Duration::from_secs(900),
        "Could not install LangGraph dependencies from its pinned uv.lock",
    )?;

    phase(directory, "checkingSdk");
    run_command(
        uv_command(installer, directory, env, "SCIMESH_LANGGRAPH_UV_CACHE_DIR")
            .arg("pip")
            .arg("check")
            .arg("--python")
            .arg(&python),
        Duration::from_secs(30),
        "Installed LangGraph dependencies are incompatible",
    )?;

    let health = LangGraphScheduler::with_paths(
        python,
        LangGraphScheduler::bridge_path(env)?,
        Duration::from_secs(30),
    )?
    .with_state(env.data_dir().join("workflows/langgraph-runtime"))
    .warm_health()?;
    validate_health(&health)?;
    if health.package_version != PACKAGE_VERSION {
        return Err("Installed LangGraph package version is not pinned".into());
    }

    phase(directory, "activating");
    let pointer = ActiveInstallation {
        schema_version: 1,
        source_revision: SOURCE_REVISION.into(),
        lock_sha256: lock_hash.to_owned(),
        generation: generation_name,
    };
    let path = directory.join("active.json");
    crate::runtime::write_atomic(
        &path,
        &serde_json::to_string(&pointer).map_err(|_| "Could not encode LangGraph metadata")?,
    )
    .map_err(|_| "Could not activate the verified LangGraph runtime")?;
    crate::runtime::tighten_private(&path);
    Ok(health)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_reports_unavailable_without_side_effects() {
        let root = std::env::temp_dir().join(format!(
            "matscope-langgraph-status-{}",
            crate::runtime::random_hex(12)
        ));
        let env = Env::new(root.clone(), root.join("resources"), None, "test".into());
        let report = status(&env);
        assert_eq!(report.engine, ENGINE);
        assert!(!report.ready);
        assert!(report.error.is_some());
        assert!(!root.exists());
    }
}
