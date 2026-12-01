//! Process boundary for the pinned external EvoFlow DAG driver.
//!
//! EvoFlow selects and claims runnable nodes. Rust validates the response and
//! owns native sessions, approvals, durable receipts, and artifact contracts.

pub use super::Decision;
use super::{Definition, NodeStatus, Snapshot};
use crate::env::Env;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::{mpsc, Arc, Mutex, OnceLock, TryLockError};
use std::time::{Duration, Instant};

pub const SOURCE_REVISION: &str = "394cf42e52d1ddb4e5ee2c2b9a57057068e0dd0c";
pub const ENGINE: &str = "evoflow";
pub const PACKAGE_VERSION: &str = "1.3.56";
const MAX_PROTOCOL_BYTES: u64 = 1_048_576;
const MAX_DRIVER_PROCESSES: usize = 8;
static PROCESSES: OnceLock<Mutex<HashMap<ProcessKey, Arc<Mutex<ProcessSlot>>>>> = OnceLock::new();

#[derive(Clone, PartialEq, Eq, Hash)]
struct ProcessKey {
    python: PathBuf,
    bridge: PathBuf,
    source: PathBuf,
    state: PathBuf,
}

struct IoRequest {
    bytes: Vec<u8>,
    response: mpsc::SyncSender<Result<Vec<u8>, String>>,
}

struct DriverProcess {
    child: Child,
    requests: mpsc::Sender<IoRequest>,
    warmed: bool,
}

impl Drop for DriverProcess {
    fn drop(&mut self) {
        // This is exclusively the SDK process created by this adapter.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct ProcessSlot {
    process: Option<DriverProcess>,
    last_used: Instant,
}

fn process_slot(key: ProcessKey) -> Result<Arc<Mutex<ProcessSlot>>, String> {
    let mut pool = PROCESSES
        .get_or_init(Mutex::default)
        .lock()
        .map_err(|_| "EvoFlow process pool is unavailable")?;
    if let Some(slot) = pool.get(&key) {
        return Ok(slot.clone());
    }
    let evicted = if pool.len() >= MAX_DRIVER_PROCESSES {
        let idle = pool
            .iter()
            .filter(|(_, slot)| Arc::strong_count(slot) == 1)
            .filter_map(|(key, slot)| {
                slot.try_lock()
                    .ok()
                    .map(|slot| (key.clone(), slot.last_used))
            })
            .min_by_key(|(_, time)| *time)
            .map(|(key, _)| key)
            .ok_or("EvoFlow SDK processes are busy; retry after the current requests finish")?;
        pool.remove(&idle)
    } else {
        None
    };
    let slot = Arc::new(Mutex::new(ProcessSlot {
        process: None,
        last_used: Instant::now(),
    }));
    pool.insert(key, slot.clone());
    drop(pool);
    drop(evicted);
    Ok(slot)
}

fn bounded_line(reader: &mut impl BufRead) -> Result<Vec<u8>, String> {
    let mut output = Vec::new();
    loop {
        let available = reader
            .fill_buf()
            .map_err(|_| "Could not read the EvoFlow SDK response")?;
        if available.is_empty() {
            return Err("EvoFlow SDK closed its response stream".into());
        }
        let count = available
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(available.len(), |index| index + 1);
        if output.len() + count > MAX_PROTOCOL_BYTES as usize + 2 {
            return Err("EvoFlow SDK response exceeded its size limit".into());
        }
        output.extend_from_slice(&available[..count]);
        reader.consume(count);
        if output.last() == Some(&b'\n') {
            output.pop();
            if output.last() == Some(&b'\r') {
                output.pop();
            }
            if output.len() as u64 > MAX_PROTOCOL_BYTES {
                return Err("EvoFlow SDK response exceeded its size limit".into());
            }
            return Ok(output);
        }
    }
}

fn start_process(key: &ProcessKey) -> Result<DriverProcess, String> {
    let mut child = crate::runtime::quiet_command(&key.python)
        .arg(&key.bridge)
        .arg("--source-dir")
        .arg(&key.source)
        .arg("--state-dir")
        .arg(&key.state)
        .env("PYTHONNOUSERSITE", "1")
        .env("PYTHONUTF8", "1")
        .env("PYTHONUNBUFFERED", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "Could not start the EvoFlow SDK service")?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or("EvoFlow SDK input is unavailable")?;
    let mut stdout = BufReader::new(
        child
            .stdout
            .take()
            .ok_or("EvoFlow SDK output is unavailable")?,
    );
    let (requests, incoming) = mpsc::channel::<IoRequest>();
    std::thread::spawn(move || {
        while let Ok(request) = incoming.recv() {
            let output = (|| {
                stdin
                    .write_all(&request.bytes)
                    .and_then(|()| stdin.write_all(b"\n"))
                    .and_then(|()| stdin.flush())
                    .map_err(|_| "Could not send the EvoFlow SDK request")?;
                bounded_line(&mut stdout)
            })();
            let failed = output.is_err();
            let _ = request.response.send(output);
            if failed {
                break;
            }
        }
        // Closing stdin tells the owned SDK service to exit on EOF.
    });
    Ok(DriverProcess {
        child,
        requests,
        warmed: false,
    })
}

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Health {
    pub schema_version: u32,
    pub engine: String,
    pub source_revision: String,
    pub package_name: String,
    pub package_version: String,
    pub python_version: String,
    pub whole_sdk_import: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Request<'a> {
    schema_version: u32,
    operation: &'static str,
    capacity: usize,
    snapshot: Option<&'a Snapshot>,
}

#[derive(Clone)]
pub struct EvoFlowScheduler {
    python: PathBuf,
    bridge: PathBuf,
    source: PathBuf,
    state: PathBuf,
    timeout: Duration,
}

impl EvoFlowScheduler {
    pub fn from_env(env: &Env) -> Result<Self, String> {
        if let Some(source) = std::env::var_os("EVOFLOW_SOURCE_DIR") {
            return Self::for_source(env, PathBuf::from(source));
        }
        let (source, python) = super::evoflow_setup::active_paths(env)?;
        let bridge = Self::bridge_path(env)?;
        let mut driver = Self::with_paths(python, bridge, source, Duration::from_secs(30))?;
        driver.state = env.data_dir().join("workflows/evoflow-runtime");
        Ok(driver)
    }

    pub fn bridge_path(env: &Env) -> Result<PathBuf, String> {
        env.resource("workflow/evoflow_bridge.py")
            .ok_or_else(|| "EvoFlow driver bridge is not installed".into())
    }

    pub fn for_source(env: &Env, source: PathBuf) -> Result<Self, String> {
        let bridge = Self::bridge_path(env)?;
        let python = if let Some(configured) = std::env::var_os("SCIMESH_EVOFLOW_PYTHON") {
            PathBuf::from(configured)
        } else {
            let path = crate::runtime::enriched_path();
            ["python", "python3"]
                .into_iter()
                .find_map(|program| crate::which::find_on_path(program, Some(&path)))
                .ok_or("Install Python 3.12 or later or configure SCIMESH_EVOFLOW_PYTHON for the EvoFlow driver")?
        };
        let mut driver = Self::with_paths(python, bridge, source, Duration::from_secs(30))?;
        driver.state = env.data_dir().join("workflows/evoflow-runtime");
        Ok(driver)
    }

    /// Explicit paths let a verifier use an isolated installed engine.
    pub fn with_paths(
        python: PathBuf,
        bridge: PathBuf,
        source: PathBuf,
        timeout: Duration,
    ) -> Result<Self, String> {
        // Keep the venv executable path. Resolving its Unix symlink before
        // spawning would start the base interpreter without installed packages.
        if !python.canonicalize().is_ok_and(|target| target.is_file()) {
            return Err("EvoFlow Python is unavailable".into());
        }
        for path in [&bridge, &source] {
            crate::agent_config::reject_link(path)?;
        }
        if !python.is_file() || !bridge.is_file() || !source.is_dir() {
            return Err("EvoFlow Python, bridge, or pinned source is unavailable".into());
        }
        if timeout.is_zero() || timeout > Duration::from_secs(30) {
            return Err("Invalid EvoFlow driver deadline".into());
        }
        let state = source
            .parent()
            .ok_or("Invalid EvoFlow source location")?
            .join("sdk-store");
        Ok(Self {
            python,
            bridge,
            source,
            state,
            timeout,
        })
    }

    pub fn health(&self) -> Result<Health, String> {
        self.health_with_timeout(self.timeout)
    }

    pub fn warm_health(&self) -> Result<Health, String> {
        self.health_with_timeout(Duration::from_secs(180))
    }

    pub(crate) fn is_warm(&self) -> bool {
        let Some(pool) = PROCESSES.get() else {
            return false;
        };
        let Ok(pool) = pool.lock() else {
            return false;
        };
        let key = ProcessKey {
            python: self.python.clone(),
            bridge: self.bridge.clone(),
            source: self.source.clone(),
            state: self.state.clone(),
        };
        let Some(slot) = pool.get(&key).cloned() else {
            return false;
        };
        drop(pool);
        let Ok(mut slot) = slot.try_lock() else {
            return false;
        };
        slot.process.as_mut().is_some_and(|process| {
            process.warmed
                && process
                    .child
                    .try_wait()
                    .ok()
                    .is_some_and(|status| status.is_none())
        })
    }

    pub(crate) fn with_state(mut self, state: PathBuf) -> Self {
        self.state = state;
        self
    }

    fn health_with_timeout(&self, timeout: Duration) -> Result<Health, String> {
        let health: Health = serde_json::from_value(self.invoke_with_timeout(
            Request {
                schema_version: 1,
                operation: "health",
                capacity: 0,
                snapshot: None,
            },
            None,
            timeout,
        )?)
        .map_err(|_| "EvoFlow returned invalid SDK health metadata")?;
        validate_health(&health)?;
        Ok(health)
    }

    pub fn validate_definition(
        &self,
        definition: &Definition,
        workspace: &Path,
    ) -> Result<(), String> {
        #[derive(Deserialize)]
        struct Validation {
            #[serde(flatten)]
            health: Health,
            valid: bool,
            errors: Vec<String>,
            #[serde(rename = "warnings")]
            _warnings: Vec<String>,
        }
        let response = self.invoke(
            serde_json::json!({
                "schemaVersion": 1,
                "operation": "validateDefinition",
                "input": { "definition": definition, "workspacePath": workspace }
            }),
            None,
        )?;
        let validation: Validation = serde_json::from_value(response)
            .map_err(|_| "EvoFlow returned invalid definition validation metadata")?;
        validate_health(&validation.health)?;
        if !validation.valid || !validation.errors.is_empty() {
            return Err("The complete EvoFlow SDK rejected this workflow definition".into());
        }
        Ok(())
    }

    pub fn decide(&self, snapshot: &Snapshot, capacity: usize) -> Result<Decision, String> {
        if capacity > snapshot.limits.max_parallel_nodes as usize {
            return Err("EvoFlow scheduling capacity exceeds the run limit".into());
        }
        let decision = serde_json::from_value(self.invoke(
            Request {
                schema_version: 1,
                operation: "ready",
                capacity,
                snapshot: Some(snapshot),
            },
            None,
        )?)
        .map_err(|_| "EvoFlow returned an invalid decision")?;
        validate_decision(&decision, snapshot, capacity)?;
        Ok(decision)
    }

    pub fn save_definition(
        &self,
        definition: &Definition,
        app_id: Option<&str>,
        workspace: &Path,
        state_dir: &Path,
        scope: &str,
    ) -> Result<String, String> {
        if !matches!(scope, "project" | "builtin") {
            return Err("Invalid workflow library scope".into());
        }
        let response = self.invoke(
            serde_json::json!({
                "schemaVersion": 1,
                "operation": "saveDefinition",
                "input": {
                    "definition": definition,
                    "appId": app_id,
                    "workspacePath": workspace,
                    "libraryScope": scope,
                }
            }),
            Some(state_dir),
        )?;
        if response
            .get("schemaVersion")
            .and_then(serde_json::Value::as_u64)
            != Some(1)
            || response.get("engine").and_then(serde_json::Value::as_str) != Some(ENGINE)
            || response
                .get("sourceRevision")
                .and_then(serde_json::Value::as_str)
                != Some(SOURCE_REVISION)
        {
            return Err("EvoFlow save response does not match its pinned SDK".into());
        }
        response
            .get("appId")
            .and_then(serde_json::Value::as_str)
            .filter(|id| !id.is_empty() && id.len() <= 256)
            .map(str::to_owned)
            .ok_or_else(|| "EvoFlow did not return the saved workflow ID".into())
    }

    fn invoke(
        &self,
        request: impl Serialize,
        state: Option<&Path>,
    ) -> Result<serde_json::Value, String> {
        self.invoke_with_timeout(request, state, self.timeout)
    }

    fn invoke_with_timeout(
        &self,
        request: impl Serialize,
        state: Option<&Path>,
        timeout: Duration,
    ) -> Result<serde_json::Value, String> {
        let bytes =
            serde_json::to_vec(&request).map_err(|_| "Could not encode EvoFlow driver request")?;
        if bytes.len() as u64 > MAX_PROTOCOL_BYTES {
            return Err("EvoFlow driver request is too large".into());
        }
        let deadline = Instant::now() + timeout;
        let key = ProcessKey {
            python: self.python.clone(),
            bridge: self.bridge.clone(),
            source: self.source.clone(),
            state: state.unwrap_or(&self.state).to_path_buf(),
        };
        let slot = process_slot(key.clone())?;
        let mut slot = loop {
            match slot.try_lock() {
                Ok(guard) => break guard,
                Err(TryLockError::Poisoned(_)) => {
                    return Err("EvoFlow SDK request lock failed".into())
                }
                Err(TryLockError::WouldBlock) => {
                    if Instant::now() >= deadline {
                        return Err(
                            "EvoFlow SDK request queue timed out; no nodes were dispatched".into(),
                        );
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
        };
        if Instant::now() >= deadline {
            return Err("EvoFlow SDK request queue timed out; no nodes were dispatched".into());
        }
        slot.last_used = Instant::now();
        if slot
            .process
            .as_mut()
            .is_some_and(|process| process.child.try_wait().ok().flatten().is_some())
        {
            slot.process = None;
        }
        if slot.process.is_none() {
            slot.process = Some(start_process(&key)?);
        }
        if Instant::now() >= deadline {
            slot.process = None;
            return Err("EvoFlow SDK startup timed out; no nodes were dispatched".into());
        }
        let (response, incoming) = mpsc::sync_channel(1);
        let result = (|| {
            slot.process
                .as_ref()
                .ok_or("EvoFlow SDK process is unavailable")?
                .requests
                .send(IoRequest { bytes, response })
                .map_err(|_| "EvoFlow SDK request stream closed")?;
            let output = incoming
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .map_err(|_| {
                    "EvoFlow SDK request timed out or closed; no nodes were dispatched"
                })??;
            serde_json::from_slice::<serde_json::Value>(&output)
                .map_err(|_| "EvoFlow SDK returned invalid JSON".to_string())
        })();
        if result.is_err() {
            slot.process = None;
        }
        slot.last_used = Instant::now();
        let value = result?;
        if value.get("error").is_some() {
            return Err(
                "The complete EvoFlow SDK rejected the request; no native workers were dispatched"
                    .into(),
            );
        }
        if serde_json::from_value::<Health>(value.clone())
            .is_ok_and(|health| validate_health(&health).is_ok())
        {
            if let Some(process) = slot.process.as_mut() {
                process.warmed = true;
            }
        }
        Ok(value)
    }
}

fn supported_python(version: &str) -> bool {
    let mut parts = version.split('.');
    parts.next() == Some("3")
        && parts
            .next()
            .and_then(|minor| minor.parse::<u32>().ok())
            .is_some_and(|minor| minor >= 12)
}

fn validate_health(health: &Health) -> Result<(), String> {
    if health.schema_version != 1
        || health.engine != ENGINE
        || health.source_revision != SOURCE_REVISION
        || health.package_name != "evoflow-harness"
        || health.package_version != PACKAGE_VERSION
        || !health.whole_sdk_import
        || !supported_python(&health.python_version)
    {
        return Err("EvoFlow requires the pinned complete SDK and Python 3.12 or later".into());
    }
    Ok(())
}

fn validate_identity(decision: &Decision) -> Result<(), String> {
    if decision.schema_version != 1
        || decision.engine != ENGINE
        || decision.source_revision != SOURCE_REVISION
    {
        return Err(
            "EvoFlow driver revision or protocol does not match the installed contract".into(),
        );
    }
    Ok(())
}

fn validate_decision(
    decision: &Decision,
    snapshot: &Snapshot,
    capacity: usize,
) -> Result<(), String> {
    validate_identity(decision)?;
    if decision.ready.len() > capacity
        || decision.blocked.len() > snapshot.nodes.len()
        || decision.skipped.len() > snapshot.nodes.len()
    {
        return Err("EvoFlow driver exceeded its scheduling capacity".into());
    }
    let queued: BTreeSet<&str> = snapshot
        .nodes
        .iter()
        .filter(|node| node.status == NodeStatus::Queued)
        .map(|node| node.node.id())
        .collect();
    let mut seen = BTreeSet::new();
    for id in decision
        .ready
        .iter()
        .chain(&decision.blocked)
        .chain(&decision.skipped)
    {
        if !queued.contains(id.as_str()) || !seen.insert(id.as_str()) {
            return Err("EvoFlow driver returned an unknown, duplicate, or nonqueued node".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workflow::{
        ModelPolicy, NodeExecution, OutputContract, RunControl, RunStatus, WorkflowLimits,
        WorkflowNode,
    };

    fn snapshot() -> Snapshot {
        Snapshot {
            schema_version: 1,
            engine: ENGINE.into(),
            source_revision: Some(SOURCE_REVISION.into()),
            scheduler_error: None,
            run_id: "test-run".into(),
            revision_id: "test-revision".into(),
            parent_run_id: None,
            title: "Fixture".into(),
            goal: "Test driver decisions".into(),
            status: RunStatus::Running,
            control: RunControl::Running,
            limits: WorkflowLimits::default(),
            assignments_started: 0,
            inputs: serde_json::Map::new(),
            approved_leases: Vec::new(),
            thermal_completion: None,
            sequence: 0,
            created_at: 1,
            updated_at: 1,
            nodes: vec![NodeExecution {
                node: WorkflowNode::Agent {
                    id: "a".into(),
                    expert_id: "test".into(),
                    goal: "Test".into(),
                    model: ModelPolicy::InheritExpert,
                    depends_on: vec![],
                    when: None,
                    skills: vec![],
                    inputs: vec![],
                    viewpoint: None,
                    output_contract: OutputContract::default(),
                    on_error: crate::workflow::ErrorBehavior::Fail,
                    retry_policy: None,
                },
                status: NodeStatus::Queued,
                binding: None,
                attempts: vec![],
                error: None,
                reused_from: None,
            }],
        }
    }

    fn decision() -> Decision {
        Decision {
            schema_version: 1,
            engine: ENGINE.into(),
            source_revision: SOURCE_REVISION.into(),
            ready: vec!["a".into()],
            blocked: vec![],
            skipped: vec![],
        }
    }

    #[test]
    fn transport_requires_one_complete_bounded_json_line() {
        let mut normal = std::io::Cursor::new(b"{\"valid\":true}\r\nsecond\n");
        assert_eq!(bounded_line(&mut normal).unwrap(), br#"{"valid":true}"#);
        assert_eq!(bounded_line(&mut normal).unwrap(), b"second");
        assert!(bounded_line(&mut std::io::Cursor::new(b"incomplete")).is_err());
        let mut oversized = vec![b'x'; MAX_PROTOCOL_BYTES as usize + 1];
        oversized.push(b'\n');
        assert!(bounded_line(&mut std::io::Cursor::new(oversized)).is_err());
    }

    #[test]
    #[ignore = "requires an installed pinned complete EvoFlow SDK"]
    fn complete_sdk_process_is_reused_for_health_validation_and_real_scheduling() {
        let python = PathBuf::from(
            std::env::var_os("SCIMESH_EVOFLOW_VERIFY_PYTHON").expect("SDK Python fixture"),
        );
        let source = PathBuf::from(
            std::env::var_os("SCIMESH_EVOFLOW_VERIFY_SOURCE").expect("complete source fixture"),
        );
        let bridge = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../runtime/workflow/evoflow_bridge.py");
        let state = std::env::temp_dir().join(format!(
            "matscope-evoflow-pool-{}",
            crate::runtime::random_hex(12)
        ));
        let driver = EvoFlowScheduler::with_paths(python, bridge, source, Duration::from_secs(30))
            .unwrap()
            .with_state(state.clone());
        assert_eq!(
            driver.warm_health().unwrap().package_version,
            PACKAGE_VERSION
        );
        let key = ProcessKey {
            python: driver.python.clone(),
            bridge: driver.bridge.clone(),
            source: driver.source.clone(),
            state,
        };
        let slot = process_slot(key.clone()).unwrap();
        let original_pid = slot.lock().unwrap().process.as_ref().unwrap().child.id();
        assert_eq!(driver.health().unwrap().package_version, PACKAGE_VERSION);
        let snapshot = snapshot();
        let definition = Definition {
            schema_version: 1,
            title: "Native callback fixture".into(),
            goal: "Verify the real installed SDK".into(),
            inputs_schema: Vec::new(),
            default_inputs: serde_json::Map::new(),
            nodes: snapshot
                .nodes
                .iter()
                .map(|node| node.node.clone())
                .collect(),
            limits: WorkflowLimits::default(),
            canvas: None,
        };
        driver
            .validate_definition(&definition, &driver.source)
            .unwrap();
        assert_eq!(driver.decide(&snapshot, 1).unwrap().ready, ["a"]);
        assert!(driver.invoke(serde_json::json!({ "schemaVersion": 1, "operation": "unsupportedFixtureOperation" }), None).is_err());
        assert_eq!(driver.health().unwrap().package_version, PACKAGE_VERSION);
        assert_eq!(
            slot.lock().unwrap().process.as_ref().unwrap().child.id(),
            original_pid
        );
        let held = slot.lock().unwrap();
        let mut queued = driver.clone();
        queued.timeout = Duration::from_millis(1);
        assert!(std::thread::spawn(move || queued.health())
            .join()
            .unwrap()
            .is_err());
        assert_eq!(held.process.as_ref().unwrap().child.id(), original_pid);
        drop(held);
        let mut timed_out = driver.clone();
        slot.lock().unwrap().process = None;
        timed_out.timeout = Duration::from_millis(1);
        assert!(timed_out.health().is_err());
        assert!(slot.lock().unwrap().process.is_none());
        assert_eq!(
            driver.warm_health().unwrap().package_version,
            PACKAGE_VERSION
        );
        assert_ne!(
            slot.lock().unwrap().process.as_ref().unwrap().child.id(),
            original_pid
        );
        PROCESSES.get().unwrap().lock().unwrap().remove(&key);
        // Dropping the final slot closes only this test's owned SDK process.
        drop(slot);
    }

    #[test]
    fn health_requires_complete_sdk_and_exact_package_identity() {
        let mut health = Health {
            schema_version: 1,
            engine: ENGINE.into(),
            source_revision: SOURCE_REVISION.into(),
            package_name: "evoflow-harness".into(),
            package_version: PACKAGE_VERSION.into(),
            python_version: "3.12.12".into(),
            whole_sdk_import: true,
        };
        assert!(validate_health(&health).is_ok());
        health.whole_sdk_import = false;
        assert!(validate_health(&health).is_err());
        health.whole_sdk_import = true;
        health.package_name = "evoflow".into();
        assert!(validate_health(&health).is_err());
        health.package_name = "evoflow-harness".into();
        health.python_version = "3.11.0".into();
        assert!(validate_health(&health).is_err());
    }

    #[test]
    fn accepts_only_pinned_queued_capacity_bound_decisions() {
        let snapshot = snapshot();
        assert!(validate_decision(&decision(), &snapshot, 1).is_ok());
        assert!(validate_decision(&decision(), &snapshot, 0).is_err());
        let mut invalid = decision();
        invalid.source_revision = "other".into();
        assert!(validate_decision(&invalid, &snapshot, 1).is_err());
        invalid = decision();
        invalid.blocked.push("a".into());
        assert!(validate_decision(&invalid, &snapshot, 1).is_err());
        invalid = decision();
        invalid.ready[0] = "unknown".into();
        assert!(validate_decision(&invalid, &snapshot, 1).is_err());
    }
}
