pub(crate) mod deterministic;
pub mod engine;
pub mod evoflow;
pub mod evoflow_setup;
pub mod expr;
pub mod langgraph;
pub mod langgraph_setup;
pub mod library;
pub mod python_bridge;
mod store;
pub(crate) mod thermal;
pub mod types;
pub(crate) mod validation;

use rusqlite::params;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use store::{id, timestamp, Store};
pub use types::*;

pub trait WorkflowScheduler: Send + Sync {
    fn engine(&self) -> &str;
    fn source_revision(&self) -> Option<&str>;
    fn health(&self) -> Result<(), String>;
    fn validate_definition(&self, definition: &Definition, workspace: &Path) -> Result<(), String>;
    fn decide(&self, snapshot: &Snapshot, capacity: usize) -> Result<Decision, String>;
}

/// Loads the pinned external EvoFlow driver on demand.
pub struct EvoFlowDriver(pub crate::Env);

impl WorkflowScheduler for EvoFlowDriver {
    fn engine(&self) -> &str {
        evoflow::ENGINE
    }
    fn source_revision(&self) -> Option<&str> {
        Some(evoflow::SOURCE_REVISION)
    }
    fn health(&self) -> Result<(), String> {
        evoflow::EvoFlowScheduler::from_env(&self.0)?
            .health()
            .map(|_| ())
    }
    fn validate_definition(&self, definition: &Definition, workspace: &Path) -> Result<(), String> {
        evoflow::EvoFlowScheduler::from_env(&self.0)?.validate_definition(definition, workspace)
    }
    fn decide(&self, snapshot: &Snapshot, capacity: usize) -> Result<Decision, String> {
        evoflow::EvoFlowScheduler::from_env(&self.0)?.decide(snapshot, capacity)
    }
}

/// Loads the pinned LangGraph driver on demand.
pub struct LangGraphDriver(pub crate::Env);

impl WorkflowScheduler for LangGraphDriver {
    fn engine(&self) -> &str {
        langgraph::ENGINE
    }
    fn source_revision(&self) -> Option<&str> {
        Some(langgraph::SOURCE_REVISION)
    }
    fn health(&self) -> Result<(), String> {
        langgraph::LangGraphScheduler::from_env(&self.0)?
            .health()
            .map(|_| ())
    }
    fn validate_definition(&self, definition: &Definition, workspace: &Path) -> Result<(), String> {
        langgraph::LangGraphScheduler::from_env(&self.0)?.validate_definition(definition, workspace)
    }
    fn decide(&self, snapshot: &Snapshot, capacity: usize) -> Result<Decision, String> {
        langgraph::LangGraphScheduler::from_env(&self.0)?.decide(snapshot, capacity)
    }
}

/// Durable workspace host. Active scheduler decides DAG readiness; only the executor accesses OpenCode.
pub struct WorkflowHost {
    workspace: PathBuf,
    store: Mutex<Store>,
    executor: Arc<dyn WorkflowExecutor>,
    scheduler: Arc<dyn WorkflowScheduler>,
    env: Option<crate::Env>,
    dispatch_admission: Mutex<()>,
    worker_started: AtomicBool,
    worker_stopped: AtomicBool,
}

impl WorkflowHost {
    pub fn open(
        workspace: &Path,
        executor: Arc<dyn WorkflowExecutor>,
        scheduler: Arc<dyn WorkflowScheduler>,
    ) -> Result<Arc<Self>, String> {
        let workspace = store::canonical_workspace(workspace)?;
        let host = Arc::new(Self {
            store: Mutex::new(Store::open(&workspace)?),
            workspace,
            executor,
            scheduler,
            env: None,
            dispatch_admission: Mutex::new(()),
            worker_started: AtomicBool::new(false),
            worker_stopped: AtomicBool::new(false),
        });
        host.recover_saved_intents()?;
        Ok(host)
    }

    pub fn open_with_env(
        workspace: &Path,
        executor: Arc<dyn WorkflowExecutor>,
        env: crate::Env,
    ) -> Result<Arc<Self>, String> {
        let workspace = store::canonical_workspace(workspace)?;
        let scheduler = engine::active_scheduler(&env);
        let host = Arc::new(Self {
            store: Mutex::new(Store::open(&workspace)?),
            workspace,
            executor,
            scheduler,
            env: Some(env),
            dispatch_admission: Mutex::new(()),
            worker_started: AtomicBool::new(false),
            worker_stopped: AtomicBool::new(false),
        });
        host.recover_saved_intents()?;
        Ok(host)
    }

    fn active_scheduler(&self) -> Arc<dyn WorkflowScheduler> {
        match &self.env {
            Some(env) => engine::active_scheduler(env),
            None => self.scheduler.clone(),
        }
    }

    fn scheduler_for_run(&self, snapshot: &Snapshot) -> Result<Arc<dyn WorkflowScheduler>, String> {
        match &self.env {
            Some(env) => {
                let kind = EngineKind::parse(&snapshot.engine)?;
                Ok(engine::scheduler_for_kind(env, kind))
            }
            None => Ok(self.scheduler.clone()),
        }
    }

    pub fn workspace(&self) -> &Path {
        &self.workspace
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Store>, String> {
        self.store
            .lock()
            .map_err(|_| "Workflow store lock was poisoned".into())
    }

    pub fn create_draft(&self, definition: Definition) -> Result<Draft, String> {
        validation::definition(&definition)?;
        let draft = Draft {
            id: id("draft")?,
            revision: 1,
            definition,
            updated_at: timestamp(),
        };
        self.lock()?
            .connection
            .execute(
                "INSERT INTO workflow_drafts(id,json) VALUES(?1,?2)",
                params![
                    draft.id,
                    serde_json::to_string(&draft).map_err(|e| e.to_string())?
                ],
            )
            .map_err(|e| e.to_string())?;
        Ok(draft)
    }

    pub fn revise_draft(
        &self,
        draft_id: &str,
        expected_revision: u64,
        definition: Definition,
    ) -> Result<Draft, String> {
        validation::identity(draft_id)?;
        validation::definition(&definition)?;
        let store = self.lock()?;
        let mut draft = store.draft(draft_id)?;
        if draft.revision != expected_revision {
            return Err("Draft changed; reload it before applying edits".into());
        }
        draft.revision += 1;
        draft.updated_at = timestamp();
        draft.definition = definition;
        store
            .connection
            .execute(
                "UPDATE workflow_drafts SET json=?1 WHERE id=?2",
                params![
                    serde_json::to_string(&draft).map_err(|e| e.to_string())?,
                    draft_id
                ],
            )
            .map_err(|e| e.to_string())?;
        Ok(draft)
    }

    pub fn list_drafts(&self) -> Result<Vec<Draft>, String> {
        self.lock()?.drafts()
    }
    pub fn get_draft(&self, draft_id: &str) -> Result<Draft, String> {
        validation::identity(draft_id)?;
        self.lock()?.draft(draft_id)
    }
    pub fn get_revision(&self, revision_id: &str) -> Result<Revision, String> {
        validation::identity(revision_id)?;
        self.lock()?.revision(revision_id)
    }

    pub fn publish(&self, draft_id: &str, expected_revision: u64) -> Result<Revision, String> {
        let draft = self.get_draft(draft_id)?;
        if draft.revision != expected_revision {
            return Err("Draft changed; reload before publication".into());
        }
        validation::definition(&draft.definition)?;
        for node in &draft.definition.nodes {
            if node.requires_model_binding() {
                validate_binding(node, &self.executor.resolve(&self.workspace, node)?)?;
            }
        }
        let revision = Revision {
            id: id("revision")?,
            draft_id: draft.id,
            draft_revision: draft.revision,
            definition: draft.definition,
            published_at: timestamp(),
        };
        let store = self.lock()?;
        if store.draft(draft_id)?.revision != expected_revision {
            return Err("Draft changed during publication".into());
        }
        store
            .connection
            .execute(
                "INSERT INTO workflow_revisions(id,json) VALUES(?1,?2)",
                params![
                    revision.id,
                    serde_json::to_string(&revision).map_err(|e| e.to_string())?
                ],
            )
            .map_err(|e| e.to_string())?;
        Ok(revision)
    }

    pub fn start(&self, revision_id: &str, request_id: &str) -> Result<Snapshot, String> {
        validation::identity(request_id)?;
        if let Some(existing) = self.lock()?.existing_start(request_id)? {
            if existing.revision_id != revision_id {
                return Err("Start request identity already refers to another revision".into());
            }
            return Ok(existing);
        }
        let scheduler = self.active_scheduler();
        scheduler.health()?;
        let revision = self.get_revision(revision_id)?;
        scheduler.validate_definition(&revision.definition, &self.workspace)?;
        let mut run = self.make_run(&revision, scheduler.as_ref(), None)?;
        let mut store = self.lock()?;
        if let Some(existing) = store.existing_start(request_id)? {
            if existing.revision_id != revision_id {
                return Err("Start request identity already refers to another revision".into());
            }
            return Ok(existing);
        }
        store.insert_run(&mut run, request_id)?;
        Ok(run)
    }

    fn make_run(
        &self,
        revision: &Revision,
        scheduler: &dyn WorkflowScheduler,
        runtime_inputs: Option<serde_json::Map<String, serde_json::Value>>,
    ) -> Result<Snapshot, String> {
        let mut nodes = Vec::new();
        for node in &revision.definition.nodes {
            let binding = if node.requires_model_binding() {
                let binding = self.executor.resolve(&self.workspace, node)?;
                validate_binding(node, &binding)?;
                Some(binding)
            } else {
                None
            };
            nodes.push(NodeExecution {
                node: node.clone(),
                status: NodeStatus::Queued,
                binding,
                attempts: Vec::new(),
                error: None,
                reused_from: None,
            });
        }
        let mut inputs = revision.definition.default_inputs.clone();
        for field in &revision.definition.inputs_schema {
            if !inputs.contains_key(&field.key) {
                if let Some(default_val) = &field.default_value {
                    inputs.insert(field.key.clone(), default_val.clone());
                }
            }
        }
        if let Some(supplied) = runtime_inputs {
            for (k, v) in supplied {
                inputs.insert(k, v);
            }
        }
        for field in &revision.definition.inputs_schema {
            if field.required && !inputs.contains_key(&field.key) {
                return Err(format!("Missing required workflow input: {}", field.key));
            }
        }
        let now = timestamp();
        Ok(Snapshot {
            schema_version: 1,
            engine: scheduler.engine().into(),
            source_revision: scheduler.source_revision().map(str::to_owned),
            scheduler_error: None,
            run_id: id("workflow")?,
            revision_id: revision.id.clone(),
            parent_run_id: None,
            title: revision.definition.title.clone(),
            goal: revision.definition.goal.clone(),
            status: RunStatus::Running,
            control: RunControl::Running,
            limits: revision.definition.limits.clone(),
            assignments_started: 0,
            inputs,
            approved_leases: Vec::new(),
            thermal_completion: None,
            nodes,
            sequence: 0,
            created_at: now,
            updated_at: now,
        })
    }

    /// Run an edited definition directly. The immutable revision is an
    /// execution receipt and never creates an entry in the workflow library.
    pub fn start_temporary(
        &self,
        definition: Definition,
        request_id: &str,
    ) -> Result<Snapshot, String> {
        self.start_temporary_with_inputs(definition, request_id, None)
    }

    pub fn start_temporary_with_inputs(
        &self,
        definition: Definition,
        request_id: &str,
        runtime_inputs: Option<serde_json::Map<String, serde_json::Value>>,
    ) -> Result<Snapshot, String> {
        self.start_temporary_bound(definition, request_id, runtime_inputs, None)
    }

    pub(crate) fn restart_thermal_research(
        &self,
        run_id: &str,
        request_id: &str,
        guide_sha256: &str,
    ) -> Result<Snapshot, String> {
        validation::identity(request_id)?;
        let source = self.inspect(run_id)?;
        let Some(mut completion) = source.thermal_completion else {
            return Err("Select a thermal research run to start again".into());
        };
        if !matches!(source.status, RunStatus::Complete | RunStatus::Failed | RunStatus::Cancelled) {
            return Err("Finish or cancel the thermal research run before starting again".into());
        }
        let brief = source.inputs.get("brief").ok_or("Thermal research brief is missing")?;
        let brief = serde_json::from_value(brief.clone()).map_err(|error| error.to_string())?;
        let request_hash = thermal::hex_digest(format!("{run_id}:{request_id}").as_bytes());
        let request_id = format!("thermal-restart-{request_hash}");
        let definition = thermal::definition(brief, &request_id, guide_sha256)?;
        completion.delivered = false;
        self.start_temporary_bound(definition, &request_id, None, Some(completion))
    }

    pub(crate) fn start_temporary_bound(
        &self,
        definition: Definition,
        request_id: &str,
        runtime_inputs: Option<serde_json::Map<String, serde_json::Value>>,
        thermal_completion: Option<ThermalCompletion>,
    ) -> Result<Snapshot, String> {
        validation::identity(request_id)?;
        validation::definition(&definition)?;
        let existing = self.lock()?.existing_start(request_id)?;
        if let Some(existing) = existing {
            if self.get_revision(&existing.revision_id)?.definition != definition {
                return Err("Start request identity belongs to a different workflow".into());
            }
            return Ok(existing);
        }
        let scheduler = self.active_scheduler();
        scheduler.health()?;
        scheduler.validate_definition(&definition, &self.workspace)?;
        let revision = Revision {
            id: id("revision")?,
            draft_id: String::new(),
            draft_revision: 0,
            definition,
            published_at: timestamp(),
        };
        let mut run = self.make_run(&revision, scheduler.as_ref(), runtime_inputs)?;
        run.thermal_completion = thermal_completion;
        let mut store = self.lock()?;
        if let Some(existing) = store.existing_start(request_id)? {
            if store.revision(&existing.revision_id)?.definition != revision.definition {
                return Err("Start request identity belongs to a different workflow".into());
            }
            return Ok(existing);
        }
        let transaction = store
            .connection
            .transaction()
            .map_err(|error| error.to_string())?;
        transaction
            .execute(
                "INSERT INTO workflow_revisions(id,json) VALUES(?1,?2)",
                params![
                    revision.id,
                    serde_json::to_string(&revision).map_err(|error| error.to_string())?
                ],
            )
            .map_err(|error| error.to_string())?;
        transaction.commit().map_err(|error| error.to_string())?;
        store.insert_run(&mut run, request_id)?;
        Ok(run)
    }

    pub fn list_runs(&self) -> Result<Vec<Snapshot>, String> {
        self.lock()?.runs()
    }

    pub fn has_active_runs(&self) -> Result<bool, String> {
        Ok(self.list_runs()?.iter().any(|run| {
            run.nodes
                .iter()
                .any(|node| node.status.active() || node.status == NodeStatus::RecoveryRequired)
                || (run.control == RunControl::Running
                    && !matches!(
                        run.status,
                        RunStatus::Complete | RunStatus::Failed | RunStatus::Cancelled
                    ))
        }))
    }
    pub fn inspect(&self, run_id: &str) -> Result<Snapshot, String> {
        validation::identity(run_id)?;
        self.lock()?.run(run_id)
    }
    pub fn events_after(&self, run_id: &str, sequence: u64) -> Result<Vec<Event>, String> {
        self.inspect(run_id)?;
        self.lock()?.events(run_id, sequence)
    }

    pub fn export_run(&self, run_id: &str) -> Result<RunExport, String> {
        let store = self.lock()?;
        let snapshot = store.run(run_id)?;
        let revision = store.revision(&snapshot.revision_id)?;
        let mut events = Vec::new();
        let mut after = 0;
        loop {
            let page = store.events(run_id, after)?;
            if page.is_empty() {
                break;
            }
            after = page.last().ok_or("Missing event cursor")?.sequence;
            events.extend(page);
        }
        Ok(RunExport {
            schema_version: 1,
            engine: snapshot.engine.clone(),
            exported_at: timestamp(),
            snapshot,
            revision,
            events,
        })
    }

    /// SQLite takes one consistent snapshot of workflow state and host intents.
    /// Native external effects still need reconciliation after any restore.
    pub fn backup_store(&self) -> Result<BackupManifest, String> {
        let store = self.lock()?;
        let state = store::state_directory(&self.workspace)?;
        let dir = state.join("workflow-snapshots");
        store::reject_state_link(&dir)?;
        match std::fs::create_dir(&dir) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.to_string()),
        }
        store::reject_state_link(&dir)?;
        if !dir.is_dir()
            || !dir
                .canonicalize()
                .map_err(|e| e.to_string())?
                .starts_with(&self.workspace)
        {
            return Err("Workflow snapshot directory escapes the workspace".into());
        }
        let stem = id("snapshot")?;
        let relative = format!(".openscience/workflow-snapshots/{stem}.db");
        let database = self.workspace.join(&relative);
        drop(store::create_state_file(&database)?);
        {
            let mut destination = store::open_database(&database)?;
            let backup = rusqlite::backup::Backup::new(&store.connection, &mut destination)
                .map_err(|e| e.to_string())?;
            backup
                .run_to_completion(128, std::time::Duration::from_millis(5), None)
                .map_err(|e| e.to_string())?;
        }
        let manifest = BackupManifest {
            schema_version: 1,
            engine: "matscope-workflow-store".into(),
            created_at: timestamp(),
            database: validation::artifact(&self.workspace, &relative)?,
            run_watermarks: store
                .runs()?
                .into_iter()
                .map(|run| RunWatermark {
                    run_id: run.run_id,
                    sequence: run.sequence,
                    status: run.status,
                })
                .collect(),
        };
        use std::io::Write;
        let mut file = store::create_state_file(&dir.join(format!("{stem}.json")))?;
        file.write_all(&serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        Ok(manifest)
    }

    pub fn control(&self, run_id: &str, command: ControlCommand) -> Result<Snapshot, String> {
        if matches!(
            command,
            ControlCommand::Resume | ControlCommand::Retry { .. }
        ) {
            let run = self.inspect(run_id)?;
            let scheduler = self.require_current_engine(&run)?;
            scheduler.health()?;
            if let ControlCommand::Retry { node_id } = &command {
                if self.recover_failed_review(&run, node_id)? {
                    return self.inspect(run_id);
                }
            }
        }
        // Cancel and the last dispatch check share this per-workspace gate.
        // The store lock is released before any native network request.
        let _admission = if matches!(command, ControlCommand::Cancel) {
            Some(
                self.dispatch_admission
                    .lock()
                    .map_err(|_| "Workflow dispatch lock failed")?,
            )
        } else {
            None
        };
        let mut store = self.lock()?;
        let mut run = store.run(run_id)?;
        match command {
            ControlCommand::Pause => {
                if matches!(run.status, RunStatus::Complete | RunStatus::Cancelled) {
                    return Err("A finished workflow cannot be paused".into());
                }
                run.control = RunControl::Paused;
            }
            ControlCommand::Resume => {
                if run.control == RunControl::Cancelled
                    || run
                        .nodes
                        .iter()
                        .any(|n| n.status == NodeStatus::RecoveryRequired)
                {
                    return Err("Resolve cancelled or uncertain attempts before resuming".into());
                }
                if matches!(run.status, RunStatus::Complete | RunStatus::Failed) {
                    return Err("Completed work is immutable; retry a failed node or fork".into());
                }
                run.control = RunControl::Running;
                run.scheduler_error = None;
            }
            ControlCommand::Cancel => {
                if matches!(
                    run.status,
                    RunStatus::Complete | RunStatus::Failed | RunStatus::Cancelled
                ) {
                    return Ok(run);
                }
                if run.thermal_completion.is_some() {
                    thermal::cancel(&self.workspace, &run)?;
                }
                run.control = RunControl::Cancelled;
                for node in &mut run.nodes {
                    if node.status == NodeStatus::Queued || (run.thermal_completion.is_some()
                        && thermal::is_stage(&node.node) && matches!(node.status, NodeStatus::Preparing | NodeStatus::AwaitingApproval))
                    {
                        node.status = NodeStatus::Cancelled;
                        if let Some(attempt) = node.attempts.last_mut() {
                            attempt.status = NodeStatus::Cancelled;
                            attempt.pending_approval = None;
                        }
                    }
                }
            }
            ControlCommand::Retry { node_id } => {
                if run.control == RunControl::Cancelled {
                    return Err("Cancelled runs require a fork, not retry".into());
                }
                let node = run
                    .nodes
                    .iter_mut()
                    .find(|n| n.node.id() == node_id)
                    .ok_or("Node was not found")?;
                if !matches!(
                    node.status,
                    NodeStatus::Failed | NodeStatus::Blocked | NodeStatus::Interrupted
                ) {
                    return Err("Only resolved failed or blocked nodes may be retried".into());
                }
                if node.attempts.len() >= run.limits.max_attempts as usize {
                    return Err("Node attempt budget is exhausted".into());
                }
                node.status = NodeStatus::Queued;
                node.error = None;
                run.scheduler_error = None;
                requeue_blocked_nodes(&mut run);
            }
            ControlCommand::AcknowledgeInterruption { node_id } => {
                let node = run
                    .nodes
                    .iter_mut()
                    .find(|n| n.node.id() == node_id)
                    .ok_or("Node was not found")?;
                if node.status != NodeStatus::RecoveryRequired {
                    return Err(
                        "Only an uncertain attempt can be acknowledged as interrupted".into(),
                    );
                }
                let warning = "Operator stopped tracking this unconfirmed attempt; this does not prove that external work stopped or undo its effects".to_string();
                node.status = NodeStatus::Interrupted;
                node.error = Some(warning.clone());
                if let Some(attempt) = node.attempts.last_mut() {
                    attempt.status = NodeStatus::Interrupted;
                    attempt.error = Some(warning);
                    attempt.updated_at = timestamp();
                }
                // Preserve stronger cancel intent; otherwise pause every new dispatch.
                if run.control != RunControl::Cancelled {
                    run.control = RunControl::Paused;
                }
            }
            ControlCommand::ReplyApproval {
                node_id,
                request_id,
                approved,
                payload,
                lease_scope,
            } => {
                let mut granted_lease: Option<String> = None;
                {
                    let node = run
                        .nodes
                        .iter_mut()
                        .find(|n| n.node.id() == node_id)
                        .ok_or("Node was not found")?;
                    if node.status != NodeStatus::AwaitingApproval {
                        return Err("Node is not awaiting host approval".into());
                    }
                    let attempt = node.attempts.last_mut().ok_or("Attempt was not found")?;
                    let pending = attempt
                        .pending_approval
                        .clone()
                        .ok_or("No pending approval request on this node")?;
                    if pending.request_id != request_id {
                        return Err("Approval request identity does not match".into());
                    }
                    if !approved {
                        let msg = "Operator rejected the workflow step".to_string();
                        node.status = NodeStatus::Blocked;
                        node.error = Some(msg.clone());
                        attempt.status = NodeStatus::Blocked;
                        attempt.pending_approval = None;
                        attempt.error = Some(msg);
                        attempt.updated_at = timestamp();
                    } else if pending.kind == ApprovalKind::HumanGate {
                        if let WorkflowNode::HumanGate {
                            review_artifacts,
                            form_fields,
                            ..
                        } = &node.node
                        {
                            let data = payload.unwrap_or_else(|| serde_json::json!({}));
                            let map = data
                                .as_object()
                                .ok_or("Human gate payload must be a JSON object")?;
                            for field in form_fields {
                                if field.required
                                    && map.get(&field.key).is_none_or(|v| {
                                        v.is_null() || v.as_str().is_some_and(|s| s.trim().is_empty())
                                    })
                                {
                                    return Err(format!(
                                        "Missing required human gate field: {}",
                                        field.label
                                    ));
                                }
                            }
                            let mut receipts = attempt.input_receipts.clone();
                            for path in review_artifacts {
                                let receipt = validation::artifact(&self.workspace, path)?;
                                if !receipts.iter().any(|r| r.path == receipt.path) {
                                    receipts.push(receipt);
                                }
                            }
                            let summary = map
                                .get("comment")
                                .or_else(|| map.get("note"))
                                .and_then(serde_json::Value::as_str)
                                .map(str::to_owned)
                                .unwrap_or_else(|| "Human gate approved.".into());
                            attempt.handoff = Some(Handoff {
                                protocol: "matscope.expert.result".into(),
                                schema_version: 1,
                                assignment_id: attempt.id.clone(),
                                status: HandoffStatus::Complete,
                                summary,
                                evidence: review_artifacts
                                    .iter()
                                    .map(|p| Evidence::Artifact {
                                        path: p.clone(),
                                        description: "Reviewed artifact approved at human gate".into(),
                                    })
                                    .collect(),
                                artifacts: review_artifacts.clone(),
                                limitations: Vec::new(),
                            });
                            attempt.outputs = Some(data);
                            attempt.artifacts = receipts;
                            attempt.pending_approval = None;
                            attempt.status = NodeStatus::Complete;
                            attempt.updated_at = timestamp();
                            node.status = NodeStatus::Complete;
                            node.error = None;
                        }
                    } else {
                        if lease_scope.as_deref() == Some("run") {
                            granted_lease = deterministic::lease_key_for_node(&node.node);
                        }
                        attempt.host_approved = true;
                        attempt.pending_approval = None;
                        attempt.status = NodeStatus::Preparing;
                        attempt.updated_at = timestamp();
                        node.status = NodeStatus::Preparing;
                        node.error = None;
                    }
                }
                if let Some(key) = granted_lease {
                    if !run.approved_leases.contains(&key) {
                        run.approved_leases.push(key);
                    }
                }
            }
        }
        derive_status(&mut run);
        store.save_run(
            &mut run,
            "run.controlled",
            None,
            None,
            "Workflow control intent was persisted",
        )?;
        let requests = active_requests(&self.workspace, &run);
        let cancelling = run.control == RunControl::Cancelled;
        drop(store);
        if cancelling {
            for request in requests {
                if request.session_id.is_some() {
                    let _ = self.executor.cancel(&request);
                }
            }
        }
        self.inspect(run_id)
    }

    pub(crate) fn review_request(
        &self, run_id: &str, node_id: &str, attempt_id: &str, session: &str,
    ) -> Result<(ExecutionRequest, Option<ArtifactReceipt>), String> {
        let run = self.inspect(run_id)?;
        let request = request_for(&self.workspace, &run, node_id)
            .filter(|request| request.attempt_id == attempt_id && request.session_id.as_deref() == Some(session))
            .ok_or("The thermal review session does not own the current attempt")?;
        let path = thermal::review_path(&request).ok_or("This assignment does not accept thermal review submissions")?;
        let node = matching_node_ref(&run, &request).ok_or("The thermal review attempt is unavailable")?;
        if run.control == RunControl::Cancelled {
            return Err("The thermal research run was cancelled".into());
        }
        if node.status == NodeStatus::Complete {
            let receipt = node.attempts.last().and_then(|attempt| attempt.artifacts.iter().find(|receipt| receipt.path == path))
                .ok_or("The completed review has no artifact receipt")?;
            return Ok((request, Some(receipt.clone())));
        }
        if !matches!(node.status, NodeStatus::Dispatching | NodeStatus::Running | NodeStatus::AwaitingApproval | NodeStatus::RecoveryRequired) {
            return Err("The thermal review attempt is no longer active".into());
        }
        Ok((request, None))
    }

    fn recover_failed_review(&self, run: &Snapshot, node_id: &str) -> Result<bool, String> {
        use crate::workflow_runtime::INVALID_EXPERT_HANDOFF;
        let Some(request) = request_for(&self.workspace, run, node_id) else { return Ok(false); };
        let recoverable = |node: &NodeExecution| {
            node.status == NodeStatus::Failed && node.error.as_deref() == Some(INVALID_EXPERT_HANDOFF)
        };
        if run.control == RunControl::Cancelled || thermal::review_path(&request).is_none()
            || !matching_node_ref(run, &request).is_some_and(recoverable) {
            return Ok(false);
        }
        let Some((handoff, receipt)) = self.executor.recover_review(&request) else { return Ok(false); };
        let mut store = self.lock()?;
        let mut latest = store.run(&request.run_id)?;
        if latest.control == RunControl::Cancelled {
            return Ok(false);
        }
        let Some(node) = matching_node(&mut latest, &request) else { return Ok(false); };
        if node.status == NodeStatus::Complete {
            return Ok(true);
        }
        if !recoverable(node) {
            return Ok(false);
        }
        let Ok(artifacts) = validation::handoff(&self.workspace, &request, &handoff) else { return Ok(false); };
        if !artifacts.contains(&receipt) {
            return Ok(false);
        }
        let attempt = node.attempts.last_mut().ok_or("Attempt was not found")?;
        attempt.handoff = Some(handoff);
        attempt.artifacts = artifacts;
        attempt.status = NodeStatus::Complete;
        attempt.updated_at = timestamp();
        attempt.error = None;
        node.status = NodeStatus::Complete;
        node.error = None;
        requeue_blocked_nodes(&mut latest);
        derive_status(&mut latest);
        store.save_run(&mut latest, "node.review_recovered", Some(node_id), Some(&request.attempt_id),
            "Recovered the submitted review from the original expert session and its verified artifact")?;
        Ok(true)
    }

    pub fn fork_run(
        &self,
        run_id: &str,
        revision_id: &str,
        request_id: &str,
        reuse_successful: bool,
    ) -> Result<Snapshot, String> {
        validation::identity(request_id)?;
        if let Some(existing) = self.lock()?.existing_start(request_id)? {
            if existing.revision_id != revision_id
                || existing.parent_run_id.as_deref() != Some(run_id)
            {
                return Err("Fork request identity belongs to another operation".into());
            }
            return Ok(existing);
        }
        let old = self.inspect(run_id)?;
        if old.thermal_completion.is_some() {
            return Err("Use Run again from scratch for thermal research".into());
        }
        if old.control == RunControl::Running
            && !matches!(
                old.status,
                RunStatus::Complete | RunStatus::Failed | RunStatus::Cancelled
            )
        {
            return Err("Pause the original run and let active work drain before forking".into());
        }
        if old
            .nodes
            .iter()
            .any(|n| n.status.active() || n.status == NodeStatus::RecoveryRequired)
        {
            return Err("Resolve in-flight and uncertain attempts before forking".into());
        }
        let revision = self.get_revision(revision_id)?;
        let scheduler = self.active_scheduler();
        scheduler.health()?;
        scheduler.validate_definition(&revision.definition, &self.workspace)?;
        let mut run = self.make_run(&revision, scheduler.as_ref(), None)?;
        run.parent_run_id = Some(old.run_id.clone());
        run.assignments_started = old.assignments_started;
        if reuse_successful {
            let mut reused = std::collections::HashSet::new();
            for _ in 0..run.nodes.len() {
                for current in &mut run.nodes {
                    if reused.contains(current.node.id())
                        || !current
                            .node
                            .dependencies()
                            .iter()
                            .all(|d| reused.contains(d.as_str()))
                    {
                        continue;
                    }
                    if let Some(previous) = old.nodes.iter().find(|n| {
                        n.status == NodeStatus::Complete
                            && n.node == current.node
                            && n.binding == current.binding
                    }) {
                        if let Some(attempt) = previous.attempts.last() {
                            let receipts_valid = attempt
                                .artifacts
                                .iter()
                                .chain(attempt.input_receipts.iter())
                                .all(|r| {
                                    validation::artifact(&self.workspace, &r.path)
                                        .is_ok_and(|now| now == *r)
                                });
                            if receipts_valid {
                                current.status = NodeStatus::Complete;
                                current.attempts = previous.attempts.clone();
                                current.reused_from = Some(old.run_id.clone());
                                reused.insert(current.node.id().to_owned());
                            }
                        }
                    }
                }
            }
        }
        derive_status(&mut run);
        let mut store = self.lock()?;
        if let Some(existing) = store.existing_start(request_id)? {
            if existing.revision_id != revision_id
                || existing.parent_run_id.as_deref() != Some(run_id)
            {
                return Err("Fork request identity belongs to another operation".into());
            }
            return Ok(existing);
        }
        store.insert_run(&mut run, request_id)?;
        Ok(run)
    }

    /// Start the headless polling worker once. SQLite state outlives this process.
    pub fn start_worker(self: &Arc<Self>) -> Result<(), String> {
        if self.worker_started.swap(true, Ordering::SeqCst) {
            if self.worker_stopped.load(Ordering::SeqCst) {
                return Err("Previous workflow worker is stopping; retry after it drains".into());
            }
            return Ok(());
        }
        self.worker_stopped.store(false, Ordering::SeqCst);
        let weak = Arc::downgrade(self);
        std::thread::Builder::new()
            .name("matscope-workflow".into())
            .spawn(move || loop {
                let Some(host) = weak.upgrade() else {
                    break;
                };
                if host.worker_stopped.load(Ordering::SeqCst) {
                    host.worker_started.store(false, Ordering::SeqCst);
                    break;
                }
                let _ = host.poll_once_with(|run_id, node_id, thermal| {
                    if !thermal {
                        return host.execute_approved_deterministic(run_id, node_id);
                    }
                    let worker = host.clone();
                    let (run, node) = (run_id.to_owned(), node_id.to_owned());
                    std::thread::Builder::new()
                        .name("matscope-thermal-stage".into())
                        .spawn(move || {
                            let _ = worker.execute_approved_deterministic(&run, &node);
                        })
                        .map(|_| ())
                        .map_err(|error| error.to_string())
                });
                drop(host);
                std::thread::sleep(std::time::Duration::from_millis(350));
            })
            .map_err(|e| {
                self.worker_started.store(false, Ordering::SeqCst);
                e.to_string()
            })?;
        Ok(())
    }

    pub fn stop_worker(&self) {
        self.worker_stopped.store(true, Ordering::SeqCst);
    }

    /// Stop admission and fence in-flight receipts without replaying native work.
    pub fn shutdown(&self) -> Result<(), String> {
        self.stop_worker();
        self.recover_saved_intents()
    }
    pub fn is_worker_running(&self) -> bool {
        self.worker_started.load(Ordering::SeqCst)
    }
    pub fn is_worker_stopped(&self) -> bool {
        self.worker_stopped.load(Ordering::SeqCst)
    }

    fn recover_saved_intents(&self) -> Result<(), String> {
        let mut store = self.lock()?;
        for mut run in store.runs()? {
            let mut changed = false;
            if self.require_current_engine(&run).is_err() && run.control == RunControl::Running {
                run.control = RunControl::Paused;
                run.scheduler_error = Some("This run belongs to a previous workflow engine; inspect its receipts and explicitly fork to migrate".into());
                changed = true;
            }
            for node in &mut run.nodes {
                if run.thermal_completion.is_some() && thermal::is_stage(&node.node) {
                    if node.status == NodeStatus::Running {
                        let status = if run.control == RunControl::Cancelled { NodeStatus::Cancelled } else { NodeStatus::Preparing };
                        node.status = status.clone();
                        if let Some(attempt) = node.attempts.last_mut() {
                            attempt.status = status;
                            attempt.generation += 1;
                        }
                        changed = true;
                    }
                    continue;
                }
                if node.status.active() {
                    node.status = NodeStatus::RecoveryRequired;
                    node.error =
                        Some("Host restarted; inspect the existing session before retrying".into());
                    if let Some(attempt) = node.attempts.last_mut() {
                        attempt.status = NodeStatus::RecoveryRequired;
                        attempt.generation += 1;
                        attempt.error = node.error.clone();
                    }
                    changed = true;
                }
            }
            if changed {
                derive_status(&mut run);
                store.save_run(
                    &mut run,
                    "run.recovery_required",
                    None,
                    None,
                    "Persisted execution intents require observation, not replay",
                )?;
            }
        }
        Ok(())
    }

    /// One deterministic scheduler iteration. Useful for both workers and tests.
    pub fn poll_once(&self) -> Result<(), String> {
        self.poll_once_with(|run, node, _| self.execute_approved_deterministic(run, node))
    }

    fn poll_once_with(
        &self,
        execute: impl Fn(&str, &str, bool) -> Result<(), String>,
    ) -> Result<(), String> {
        let runs = self.list_runs()?;
        for run in runs {
            if matches!(run.status, RunStatus::Complete | RunStatus::Failed | RunStatus::Cancelled)
                && run.thermal_completion.as_ref().is_some_and(|target| !target.delivered)
            {
                if self.env.as_ref().is_some_and(|env|
                    crate::workflow_runtime::deliver_thermal_completion(env, &self.workspace, &run)
                        .unwrap_or(false))
                {
                    let mut store = self.lock()?;
                    let mut latest = store.run(&run.run_id)?;
                    if let Some(target) = &mut latest.thermal_completion {
                        target.delivered = true;
                    }
                    store.save_run(&mut latest, "run.thermal_review_delivered", None, None,
                        "Queued thermal research review in the originating session")?;
                }
            }
            if matches!(run.status, RunStatus::Complete | RunStatus::Cancelled) {
                continue;
            }
            for request in active_requests(&self.workspace, &run) {
                if request.session_id.is_none() {
                    continue;
                }
                if run.control == RunControl::Cancelled {
                    let _ = self.executor.cancel(&request);
                }
                let observation = self
                    .executor
                    .inspect(&request)
                    .unwrap_or(Observation::Unknown);
                self.observe(&request, observation)?;
            }
            if run.control == RunControl::Running {
                let approved_deterministic: Vec<(String, bool)> = run
                    .nodes
                    .iter()
                    .filter(|n| {
                        n.status == NodeStatus::Preparing
                            && !n.node.requires_model_binding()
                            && n.attempts.last().is_some_and(|a| a.host_approved)
                    })
                    .map(|n| (n.node.id().to_string(), thermal::is_stage(&n.node)))
                    .collect();
                for (node_id, thermal) in approved_deterministic {
                    execute(&run.run_id, &node_id, thermal)?;
                }
            }
            if let Ok(scheduler) = self.require_current_engine(&run) {
                if let Err(error) = self.schedule_ready(&run.run_id, scheduler.as_ref()) {
                    let mut store = self.lock()?;
                    let mut latest = store.run(&run.run_id)?;
                    latest.control = RunControl::Paused;
                    latest.scheduler_error = Some(error);
                    derive_status(&mut latest);
                    store.save_run(&mut latest, "run.scheduler_unavailable", None, None,
                        "Workflow scheduling paused; verify the workflow engine runtime before resuming")?;
                }
            }
        }
        Ok(())
    }

    fn require_current_engine(
        &self,
        snapshot: &Snapshot,
    ) -> Result<Arc<dyn WorkflowScheduler>, String> {
        let scheduler = self.scheduler_for_run(snapshot)?;
        if snapshot.engine != scheduler.engine()
            || snapshot.source_revision.as_deref() != scheduler.source_revision()
        {
            return Err("This run uses a different workflow engine or revision; explicitly fork it to migrate".into());
        }
        Ok(scheduler)
    }

    fn schedule_ready(
        &self,
        run_id: &str,
        scheduler: &dyn WorkflowScheduler,
    ) -> Result<(), String> {
        loop {
            if self.worker_stopped.load(Ordering::SeqCst) {
                return Ok(());
            }
            let snapshot = self.inspect(run_id)?;
            if snapshot.control != RunControl::Running
                || snapshot
                    .nodes
                    .iter()
                    .any(|n| n.status == NodeStatus::RecoveryRequired)
            {
                return Ok(());
            }
            let active = snapshot.nodes.iter().filter(|n| n.status.active()).count();
            if active >= snapshot.limits.max_parallel_nodes as usize {
                return Ok(());
            }
            // Completion enters EvoFlow's outcome gate only after host receipts
            // still match the workspace. This is artifact admission, not a second
            // implementation of graph readiness or claims.
            let mut projection = snapshot.clone();
            for node in &mut projection.nodes {
                if node.status == NodeStatus::Complete {
                    let valid = node.attempts.last().is_some_and(|attempt| {
                        attempt
                            .artifacts
                            .iter()
                            .chain(&attempt.input_receipts)
                            .all(|receipt| {
                                validation::artifact(&self.workspace, &receipt.path)
                                    .is_ok_and(|now| now == *receipt)
                            })
                    });
                    if !valid {
                        node.status = NodeStatus::Failed;
                    }
                }
            }
            let decision = scheduler.decide(
                &projection,
                snapshot.limits.max_parallel_nodes as usize - active,
            )?;
            if let Some(node_id) = decision.skipped.first() {
                self.skip_node(
                    run_id,
                    node_id,
                    "Skipped because branch condition was not selected",
                )?;
                continue;
            }
            if let Some(node_id) = decision.blocked.first() {
                let error = snapshot
                    .nodes
                    .iter()
                    .find(|node| node.node.id() == node_id)
                    .and_then(|node| {
                        validated_upstream_receipts(&self.workspace, &snapshot, node).err()
                    })
                    .unwrap_or_else(|| {
                        "A dependency did not produce validated successful output".into()
                    });
                self.block_node(run_id, node_id, &error)?;
                continue;
            }
            let ready = decision
                .ready
                .first()
                .and_then(|node_id| snapshot.nodes.iter().find(|node| node.node.id() == node_id))
                .cloned();
            let Some(node) = ready else {
                return self.refresh_status(run_id);
            };
            if let Some(reason) = deterministic::should_skip_node(&snapshot, &node) {
                self.skip_node(run_id, node.node.id(), &reason)?;
                continue;
            }
            let inherited = match validated_upstream_receipts(&self.workspace, &snapshot, &node) {
                Ok(receipts) => receipts,
                Err(error) => {
                    self.block_node(run_id, node.node.id(), &error)?;
                    continue;
                }
            };
            match &node.node {
                WorkflowNode::Template {
                    template: TemplateKind::Join,
                    ..
                } => {
                    self.run_join(run_id, &node)?;
                    continue;
                }
                WorkflowNode::Template { .. } | WorkflowNode::IfElse { .. } => {
                    self.run_inline_node(run_id, &node, inherited)?;
                    continue;
                }
                WorkflowNode::HumanGate { .. }
                | WorkflowNode::Code { .. }
                | WorkflowNode::Http { .. }
                | WorkflowNode::Tool { .. } => {
                    if snapshot.assignments_started >= snapshot.limits.max_assignments {
                        self.block_node(
                            run_id,
                            node.node.id(),
                            "Run-wide assignment budget is exhausted",
                        )?;
                        continue;
                    }
                    if deterministic::lease_key_for_node(&node.node)
                        .is_some_and(|k| snapshot.approved_leases.contains(&k))
                    {
                        self.enter_leased_deterministic(run_id, &node, inherited)?;
                    } else {
                        self.enter_host_approval(run_id, &node, inherited)?;
                    }
                    continue;
                }
                WorkflowNode::Loop { .. } | WorkflowNode::Subworkflow { .. } => {
                    if snapshot.assignments_started >= snapshot.limits.max_assignments {
                        self.block_node(
                            run_id,
                            node.node.id(),
                            "Run-wide assignment budget is exhausted",
                        )?;
                        continue;
                    }
                    self.run_composite_node(run_id, &node, inherited)?;
                    continue;
                }
                WorkflowNode::Agent { .. } | WorkflowNode::Llm { .. } => {}
            }
            if snapshot.assignments_started >= snapshot.limits.max_assignments {
                self.block_node(
                    run_id,
                    node.node.id(),
                    "Run-wide assignment budget is exhausted",
                )?;
                continue;
            }
            let current = self.executor.resolve(&self.workspace, &node.node);
            if current.as_ref().ok() != node.binding.as_ref() {
                self.block_node(run_id, node.node.id(), "Effective expert/model configuration changed or is unavailable; fork into a new revision")?;
                continue;
            }
            let inputs = node
                .node
                .inputs()
                .iter()
                .map(|input| validation::artifact(&self.workspace, &input.path))
                .collect::<Result<Vec<_>, _>>();
            let mut inputs = match inputs {
                Ok(inputs) => inputs,
                Err(error) => {
                    self.block_node(run_id, node.node.id(), &error)?;
                    continue;
                }
            };
            for receipt in inherited {
                if !inputs.iter().any(|r| r.path == receipt.path) {
                    inputs.push(receipt);
                }
            }
            let Some(mut request) = self.claim(run_id, node.node.id(), inputs)? else {
                continue;
            };
            let session_id = match self.executor.prepare(&request) {
                Ok(id) if !id.trim().is_empty() && id.len() <= 512 => id,
                _ => {
                    self.observe(&request, Observation::Unknown)?;
                    continue;
                }
            };
            request.session_id = Some(session_id.clone());
            if !self.record_prepared(&request, &session_id)? {
                continue;
            }
            self.dispatch_prepared(&request)?;
        }
    }

    fn dispatch_prepared(&self, request: &ExecutionRequest) -> Result<(), String> {
        let _admission = self
            .dispatch_admission
            .lock()
            .map_err(|_| "Workflow dispatch lock failed")?;
        {
            let mut store = self.lock()?;
            let mut run = store.run(&request.run_id)?;
            if self.worker_stopped.load(Ordering::SeqCst) {
                return Ok(());
            }
            let cancelled = run.control == RunControl::Cancelled;
            let Some(node) = matching_node(&mut run, request) else {
                return Ok(());
            };
            if node.status != NodeStatus::Dispatching {
                return Ok(());
            }
            if cancelled {
                node.status = NodeStatus::Cancelled;
                if let Some(attempt) = node.attempts.last_mut() {
                    attempt.status = NodeStatus::Cancelled;
                    attempt.pending_approval = None;
                    attempt.updated_at = timestamp();
                }
                derive_status(&mut run);
                store.save_run(
                    &mut run,
                    "node.cancelled_before_dispatch",
                    Some(&request.node_id),
                    Some(&request.attempt_id),
                    "Cancelled before any prompt was submitted",
                )?;
                return Ok(());
            }
        }
        // Cancellation now waits until acceptance is observed, then interrupts
        // the owned session. It cannot interrupt an empty session before submit.
        if self.executor.dispatch(request).is_err() {
            self.observe(request, Observation::Unknown)?;
        } else {
            self.record_accepted(request)?;
        }
        Ok(())
    }

    fn claim(
        &self,
        run_id: &str,
        node_id: &str,
        inputs: Vec<ArtifactReceipt>,
    ) -> Result<Option<ExecutionRequest>, String> {
        let mut store = self.lock()?;
        if self.worker_stopped.load(Ordering::SeqCst) {
            return Ok(None);
        }
        let mut run = store.run(run_id)?;
        if run.control != RunControl::Running
            || run.nodes.iter().filter(|n| n.status.active()).count()
                >= run.limits.max_parallel_nodes as usize
            || run.assignments_started >= run.limits.max_assignments
        {
            return Ok(None);
        }
        let now = timestamp();
        let node = run
            .nodes
            .iter_mut()
            .find(|n| n.node.id() == node_id)
            .ok_or("Node was not found")?;
        if node.status != NodeStatus::Queued {
            return Ok(None);
        }
        let generation = node.attempts.last().map_or(1, |a| a.generation + 1);
        let attempt_id = id("attempt")?;
        node.attempts.push(Attempt {
            id: attempt_id.clone(),
            index: node.attempts.len() as u32 + 1,
            generation,
            status: NodeStatus::Preparing,
            session_id: None,
            created_at: now,
            updated_at: now,
            input_receipts: inputs,
            handoff: None,
            artifacts: Vec::new(),
            pending_approval: None,
            error: None,
            outputs: None,
            selected_branch: None,
            host_approved: false,
        });
        node.status = NodeStatus::Preparing;
        run.assignments_started += 1;
        store.save_run(
            &mut run,
            "node.intent_saved",
            Some(node_id),
            Some(&attempt_id),
            "Native session creation intent and frozen binding were saved",
        )?;
        Ok(request_for(&self.workspace, &run, node_id))
    }

    fn record_prepared(
        &self,
        request: &ExecutionRequest,
        session_id: &str,
    ) -> Result<bool, String> {
        let mut store = self.lock()?;
        let mut run = store.run(&request.run_id)?;
        let cancelled = run.control == RunControl::Cancelled;
        let node = match matching_node(&mut run, request) {
            Some(node) => node,
            None => return Ok(false),
        };
        let status = if cancelled {
            NodeStatus::Cancelled
        } else {
            NodeStatus::Dispatching
        };
        node.status = status.clone();
        let attempt = node.attempts.last_mut().ok_or("Attempt was not found")?;
        attempt.session_id = Some(session_id.into());
        attempt.status = status;
        attempt.updated_at = timestamp();
        derive_status(&mut run);
        store.save_run(
            &mut run,
            "node.session_saved",
            Some(&request.node_id),
            Some(&request.attempt_id),
            "Native session identity was saved before sending a model turn",
        )?;
        Ok(!cancelled)
    }

    fn record_accepted(&self, request: &ExecutionRequest) -> Result<(), String> {
        let mut store = self.lock()?;
        let mut run = store.run(&request.run_id)?;
        let node = match matching_node(&mut run, request) {
            Some(node) => node,
            None => return Ok(()),
        };
        if node.status != NodeStatus::Dispatching {
            return Ok(());
        }
        node.status = NodeStatus::Running;
        if let Some(attempt) = node.attempts.last_mut() {
            attempt.status = NodeStatus::Running;
            attempt.updated_at = timestamp();
        }
        derive_status(&mut run);
        store.save_run(
            &mut run,
            "node.accepted",
            Some(&request.node_id),
            Some(&request.attempt_id),
            "Prompt acceptance is not completion",
        )
    }

    /// Fenced observations from the trusted executor or backend collector only.
    pub fn observe(
        &self,
        request: &ExecutionRequest,
        observation: Observation,
    ) -> Result<(), String> {
        let checked = match &observation {
            Observation::Completed(value) => {
                Some(validation::handoff(&self.workspace, request, value))
            }
            Observation::ReviewCompleted { handoff, receipt } => {
                Some(validation::handoff(&self.workspace, request, handoff).and_then(|artifacts| {
                    if artifacts.contains(receipt) {
                        Ok(artifacts)
                    } else {
                        Err(format!("Review changed after submit_review: {}", receipt.path))
                    }
                }))
            }
            Observation::CompletedWithOutputs { handoff, .. } => {
                Some(validation::handoff(&self.workspace, request, handoff))
            }
            _ => None,
        };
        let mut store = self.lock()?;
        let mut run = store.run(&request.run_id)?;
        let node = match matching_node(&mut run, request) {
            Some(node) => node,
            None => return Ok(()),
        };
        if !node.status.active() && node.status != NodeStatus::RecoveryRequired {
            return Ok(());
        }
        let on_error = node.node.on_error();
        let attempt = node.attempts.last_mut().ok_or("Attempt was not found")?;
        let attempt_id = attempt.id.clone();
        let previous = node.status.clone();
        let previous_approval = attempt.pending_approval.clone();
        let mut message = None;
        match observation {
            Observation::Running => {
                node.status = NodeStatus::Running;
                attempt.pending_approval = None;
                attempt.error = None;
                node.error = None;
            }
            Observation::AwaitingApproval(approval) => {
                if approval.request_id.is_empty() || approval.resources.len() > 100 {
                    return Err("Invalid runtime approval observation".into());
                }
                if previous == NodeStatus::AwaitingApproval
                    && attempt.pending_approval.as_ref() == Some(&approval)
                {
                    return Ok(());
                }
                node.status = NodeStatus::AwaitingApproval;
                attempt.pending_approval = Some(approval);
                attempt.error = None;
                node.error = None;
            }
            Observation::Completed(handoff) | Observation::ReviewCompleted { handoff, .. } => {
                match checked.ok_or("Missing handoff validation")? {
                    Ok(receipts) => {
                        node.status = if handoff.status == HandoffStatus::Complete {
                            NodeStatus::Complete
                        } else {
                            NodeStatus::Blocked
                        };
                        attempt.artifacts = receipts;
                        attempt.handoff = Some(handoff);
                        attempt.pending_approval = None;
                        if node.status == NodeStatus::Blocked {
                            message = Some("Expert returned partial or blocked output".to_string());
                        }
                    }
                    Err(error) => {
                        node.status = NodeStatus::Failed;
                        message = Some(error);
                    }
                }
            }
            Observation::CompletedWithOutputs {
                handoff,
                outputs,
                selected_branch,
            } => {
                match checked.ok_or("Missing handoff validation")? {
                    Ok(receipts) => {
                        node.status = if handoff.status == HandoffStatus::Complete {
                            NodeStatus::Complete
                        } else {
                            NodeStatus::Blocked
                        };
                        attempt.artifacts = receipts;
                        attempt.handoff = Some(handoff);
                        attempt.outputs = outputs;
                        attempt.selected_branch = selected_branch;
                        attempt.pending_approval = None;
                        if node.status == NodeStatus::Blocked {
                            message = Some("Node returned partial or blocked output".to_string());
                        }
                    }
                    Err(error) => {
                        node.status = NodeStatus::Failed;
                        message = Some(error);
                    }
                }
            }
            Observation::Failed(error) => {
                if on_error == ErrorBehavior::Continue {
                    let (handoff, outputs, receipts) =
                        deterministic::continue_on_error_outcome(&attempt_id, &error);
                    node.status = NodeStatus::Complete;
                    attempt.handoff = Some(handoff);
                    attempt.outputs = Some(outputs);
                    attempt.artifacts = receipts;
                    attempt.pending_approval = None;
                } else {
                    node.status = NodeStatus::Failed;
                    message = Some(error.chars().take(4000).collect());
                    attempt.pending_approval = None;
                }
            }
            Observation::Unknown => {
                node.status = NodeStatus::RecoveryRequired;
                message = Some("Execution acknowledgement or completion is uncertain; inspect existing work before retrying".into());
            }
        }
        if previous == node.status
            && previous_approval == attempt.pending_approval
            && message.as_ref() == attempt.error.as_ref()
        {
            return Ok(());
        }
        attempt.status = node.status.clone();
        attempt.updated_at = timestamp();
        attempt.error = message.clone();
        node.error = message;
        derive_status(&mut run);
        store.save_run(
            &mut run,
            "node.observed",
            Some(&request.node_id),
            Some(&request.attempt_id),
            "Observed executor state was reconciled with the fenced attempt",
        )
    }

    fn run_join(&self, run_id: &str, selected: &NodeExecution) -> Result<(), String> {
        let mut store = self.lock()?;
        let mut run = store.run(run_id)?;
        if run.control != RunControl::Running {
            return Ok(());
        }
        let any_settled = selected.node.is_any_settled_join();
        let inherited = validated_upstream_receipts(&self.workspace, &run, selected)?;
        let mut upstream = Vec::new();
        let mut outputs_map = serde_json::Map::new();
        for id in selected.node.dependencies() {
            let Some(dep_node) = run.nodes.iter().find(|n| n.node.id() == id) else {
                return Ok(());
            };
            if dep_node.status == NodeStatus::Skipped && any_settled {
                continue;
            }
            if dep_node.status != NodeStatus::Complete {
                return Ok(());
            }
            let Some(attempt) = dep_node.attempts.last() else {
                return Ok(());
            };
            let Some(handoff) = attempt.handoff.clone() else {
                return Ok(());
            };
            if let Some(out) = &attempt.outputs {
                outputs_map.insert(id.clone(), out.clone());
            }
            upstream.push(handoff);
        }
        if upstream.is_empty() {
            return Ok(());
        }
        let now = timestamp();
        let attempt_id = id("attempt")?;
        let mut paths = std::collections::HashSet::new();
        let artifacts: Vec<String> = upstream
            .iter()
            .flat_map(|h| h.artifacts.iter().cloned())
            .filter(|p| paths.insert(p.clone()))
            .collect();
        let handoff = Handoff {
            protocol: "matscope.expert.result".into(),
            schema_version: 1,
            assignment_id: attempt_id.clone(),
            status: HandoffStatus::Complete,
            summary: upstream
                .iter()
                .map(|h| h.summary.as_str())
                .collect::<Vec<_>>()
                .join("\n\n"),
            evidence: upstream.iter().flat_map(|h| h.evidence.clone()).collect(),
            artifacts,
            limitations: upstream
                .iter()
                .flat_map(|h| h.limitations.clone())
                .collect(),
        };
        let node = run
            .nodes
            .iter_mut()
            .find(|n| n.node.id() == selected.node.id())
            .ok_or("Join node was not found")?;
        if node.status != NodeStatus::Queued {
            return Ok(());
        }
        node.status = NodeStatus::Complete;
        node.attempts.push(Attempt {
            id: attempt_id.clone(),
            index: 1,
            generation: 1,
            status: NodeStatus::Complete,
            session_id: None,
            created_at: now,
            updated_at: now,
            input_receipts: inherited.clone(),
            handoff: Some(handoff),
            artifacts: inherited,
            pending_approval: None,
            error: None,
            outputs: Some(serde_json::Value::Object(outputs_map)),
            selected_branch: None,
            host_approved: true,
        });
        derive_status(&mut run);
        store.save_run(
            &mut run,
            "node.joined",
            Some(selected.node.id()),
            Some(&attempt_id),
            "Validated upstream handoffs were joined without executing host code",
        )
    }

    fn skip_node(&self, run_id: &str, node_id: &str, reason: &str) -> Result<(), String> {
        let mut store = self.lock()?;
        let mut run = store.run(run_id)?;
        let node = run
            .nodes
            .iter_mut()
            .find(|n| n.node.id() == node_id)
            .ok_or("Node was not found")?;
        if node.status != NodeStatus::Queued {
            return Ok(());
        }
        node.status = NodeStatus::Skipped;
        node.error = Some(reason.chars().take(4000).collect());
        derive_status(&mut run);
        store.save_run(&mut run, "node.skipped", Some(node_id), None, reason)
    }

    fn run_inline_node(
        &self,
        run_id: &str,
        selected: &NodeExecution,
        inherited: Vec<ArtifactReceipt>,
    ) -> Result<(), String> {
        let mut store = self.lock()?;
        let mut run = store.run(run_id)?;
        if run.control != RunControl::Running {
            return Ok(());
        }
        let ctx = expr::build_context(&run, None);
        let attempt_id = id("attempt")?;
        let now = timestamp();
        let node = run
            .nodes
            .iter_mut()
            .find(|n| n.node.id() == selected.node.id())
            .ok_or("Inline node was not found")?;
        if node.status != NodeStatus::Queued {
            return Ok(());
        }
        match deterministic::execute_inline(&node.node, &attempt_id, &ctx) {
            Ok((handoff, outputs, selected_branch)) => {
                let generation = node.attempts.last().map_or(1, |a| a.generation + 1);
                node.status = NodeStatus::Complete;
                node.error = None;
                node.attempts.push(Attempt {
                    id: attempt_id.clone(),
                    index: node.attempts.len() as u32 + 1,
                    generation,
                    status: NodeStatus::Complete,
                    session_id: None,
                    created_at: now,
                    updated_at: now,
                    input_receipts: inherited.clone(),
                    handoff: Some(handoff),
                    artifacts: inherited,
                    pending_approval: None,
                    error: None,
                    outputs,
                    selected_branch,
                    host_approved: true,
                });
                derive_status(&mut run);
                store.save_run(
                    &mut run,
                    "node.inline_complete",
                    Some(selected.node.id()),
                    Some(&attempt_id),
                    "Deterministic template or branch node completed",
                )
            }
            Err(error) => {
                if node.node.on_error() == ErrorBehavior::Continue {
                    let generation = node.attempts.last().map_or(1, |a| a.generation + 1);
                    let (handoff, outputs, receipts) =
                        deterministic::continue_on_error_outcome(&attempt_id, &error);
                    node.status = NodeStatus::Complete;
                    node.error = None;
                    node.attempts.push(Attempt {
                        id: attempt_id.clone(),
                        index: node.attempts.len() as u32 + 1,
                        generation,
                        status: NodeStatus::Complete,
                        session_id: None,
                        created_at: now,
                        updated_at: now,
                        input_receipts: inherited,
                        handoff: Some(handoff),
                        artifacts: receipts,
                        pending_approval: None,
                        error: None,
                        outputs: Some(outputs),
                        selected_branch: None,
                        host_approved: true,
                    });
                    derive_status(&mut run);
                    store.save_run(
                        &mut run,
                        "node.inline_recovered",
                        Some(selected.node.id()),
                        Some(&attempt_id),
                        "Inline node recovered via onError=continue",
                    )
                } else {
                    node.status = NodeStatus::Failed;
                    node.error = Some(error.chars().take(4000).collect());
                    derive_status(&mut run);
                    store.save_run(
                        &mut run,
                        "node.inline_failed",
                        Some(selected.node.id()),
                        Some(&attempt_id),
                        &error,
                    )
                }
            }
        }
    }

    fn enter_host_approval(
        &self,
        run_id: &str,
        selected: &NodeExecution,
        inherited: Vec<ArtifactReceipt>,
    ) -> Result<(), String> {
        let mut store = self.lock()?;
        let mut run = store.run(run_id)?;
        if run.control != RunControl::Running {
            return Ok(());
        }
        let ctx = expr::build_context(&run, None);
        let mut inputs = Vec::new();
        for input in selected.node.inputs() {
            inputs.push(validation::artifact(&self.workspace, &input.path)?);
        }
        for receipt in inherited {
            if !inputs.iter().any(|r| r.path == receipt.path) {
                inputs.push(receipt);
            }
        }
        let approval = deterministic::approval_requirement(&selected.node, &ctx)?
            .ok_or("Missing host approval requirement")?;
        let now = timestamp();
        let attempt_id = id("attempt")?;
        let node = run
            .nodes
            .iter_mut()
            .find(|n| n.node.id() == selected.node.id())
            .ok_or("Node was not found")?;
        if node.status != NodeStatus::Queued {
            return Ok(());
        }
        let generation = node.attempts.last().map_or(1, |a| a.generation + 1);
        node.status = NodeStatus::AwaitingApproval;
        node.error = None;
        node.attempts.push(Attempt {
            id: attempt_id.clone(),
            index: node.attempts.len() as u32 + 1,
            generation,
            status: NodeStatus::AwaitingApproval,
            session_id: None,
            created_at: now,
            updated_at: now,
            input_receipts: inputs,
            handoff: None,
            artifacts: Vec::new(),
            pending_approval: Some(approval),
            error: None,
            outputs: None,
            selected_branch: None,
            host_approved: false,
        });
        run.assignments_started += 1;
        derive_status(&mut run);
        store.save_run(
            &mut run,
            "node.awaiting_host_approval",
            Some(selected.node.id()),
            Some(&attempt_id),
            "Deterministic workflow step or human gate is awaiting operator approval",
        )
    }

    fn enter_leased_deterministic(
        &self,
        run_id: &str,
        selected: &NodeExecution,
        inherited: Vec<ArtifactReceipt>,
    ) -> Result<(), String> {
        let mut store = self.lock()?;
        let mut run = store.run(run_id)?;
        if run.control != RunControl::Running {
            return Ok(());
        }
        let mut inputs = Vec::new();
        for input in selected.node.inputs() {
            inputs.push(validation::artifact(&self.workspace, &input.path)?);
        }
        for receipt in inherited {
            if !inputs.iter().any(|r| r.path == receipt.path) {
                inputs.push(receipt);
            }
        }
        let now = timestamp();
        let attempt_id = id("attempt")?;
        let node = run
            .nodes
            .iter_mut()
            .find(|n| n.node.id() == selected.node.id())
            .ok_or("Node was not found")?;
        if node.status != NodeStatus::Queued {
            return Ok(());
        }
        let generation = node.attempts.last().map_or(1, |a| a.generation + 1);
        node.status = NodeStatus::Preparing;
        node.error = None;
        node.attempts.push(Attempt {
            id: attempt_id.clone(),
            index: node.attempts.len() as u32 + 1,
            generation,
            status: NodeStatus::Preparing,
            session_id: None,
            created_at: now,
            updated_at: now,
            input_receipts: inputs,
            handoff: None,
            artifacts: Vec::new(),
            pending_approval: None,
            error: None,
            outputs: None,
            selected_branch: None,
            host_approved: true,
        });
        run.assignments_started += 1;
        derive_status(&mut run);
        store.save_run(
            &mut run,
            "node.leased_preparing",
            Some(selected.node.id()),
            Some(&attempt_id),
            "Deterministic workflow step approved by per-run capability lease",
        )
    }

    fn execute_approved_deterministic(&self, run_id: &str, node_id: &str) -> Result<(), String> {
        let (node_def, attempt_id, generation, ctx, inherited) = {
            let mut store = self.lock()?;
            let mut run = store.run(run_id)?;
            if run.control != RunControl::Running {
                return Ok(());
            }
            let ctx = expr::build_context(&run, None);
            let node = run
                .nodes
                .iter_mut()
                .find(|n| n.node.id() == node_id)
                .ok_or("Approved node was not found")?;
            if node.status != NodeStatus::Preparing {
                return Ok(());
            }
            let attempt = node.attempts.last_mut().ok_or("Attempt was not found")?;
            if !attempt.host_approved {
                return Ok(());
            }
            let attempt_id = attempt.id.clone();
            let generation = attempt.generation;
            let inherited = attempt.input_receipts.clone();
            node.status = NodeStatus::Running;
            attempt.status = NodeStatus::Running;
            attempt.updated_at = timestamp();
            let node_def = node.node.clone();
            derive_status(&mut run);
            store.save_run(
                &mut run,
                "node.deterministic_started",
                Some(node_id),
                Some(&attempt_id),
                "Approved deterministic workflow step started",
            )?;
            (node_def, attempt_id, generation, ctx, inherited)
        };

        let result = deterministic::execute_async_node(
            &self.workspace,
            self.env.as_ref(),
            &node_def,
            &attempt_id,
            &ctx,
        );

        let mut store = self.lock()?;
        let mut run = store.run(run_id)?;
        let node = match run.nodes.iter_mut().find(|n| n.node.id() == node_id) {
            Some(n) => n,
            None => return Ok(()),
        };
        let Some(attempt) = node.attempts.last_mut() else {
            return Ok(());
        };
        if attempt.id != attempt_id || attempt.generation != generation {
            return Ok(());
        }
        if thermal::is_stage(&node.node) && run.control == RunControl::Cancelled {
            node.status = NodeStatus::Cancelled;
            attempt.status = NodeStatus::Cancelled;
            derive_status(&mut run);
            return store.save_run(&mut run, "node.thermal_stage_cancelled", Some(node_id), Some(&attempt_id),
                "Thermal stage stopped at an operation boundary");
        }
        if result.as_ref().err().is_some_and(|error| error == thermal::BUSY) && thermal::is_stage(&node.node) {
            node.status = NodeStatus::Preparing;
            attempt.status = NodeStatus::Preparing;
            derive_status(&mut run);
            return store.save_run(&mut run, "node.thermal_stage_waiting", Some(node_id), Some(&attempt_id),
                "An earlier stage process retains its operation lock");
        }
        match result {
            Ok((handoff, outputs, mut receipts)) => {
                for r in inherited {
                    if !receipts.iter().any(|existing| existing.path == r.path) {
                        receipts.push(r);
                    }
                }
                attempt.handoff = Some(handoff);
                attempt.outputs = outputs;
                attempt.artifacts = receipts;
                attempt.status = NodeStatus::Complete;
                attempt.updated_at = timestamp();
                attempt.error = None;
                node.status = NodeStatus::Complete;
                node.error = None;
                derive_status(&mut run);
                store.save_run(
                    &mut run,
                    "node.deterministic_complete",
                    Some(node_id),
                    Some(&attempt_id),
                    "Deterministic workflow step completed with verified receipts",
                )
            }
            Err(error) => {
                let err = error.chars().take(4000).collect::<String>();
                attempt.status = NodeStatus::Failed;
                attempt.error = Some(err.clone());
                attempt.updated_at = timestamp();
                node.status = NodeStatus::Failed;
                node.error = Some(err.clone());
                derive_status(&mut run);
                store.save_run(
                    &mut run,
                    "node.deterministic_failed",
                    Some(node_id),
                    Some(&attempt_id),
                    &err,
                )
            }
        }
    }

    fn run_composite_node(
        &self,
        run_id: &str,
        selected: &NodeExecution,
        inherited: Vec<ArtifactReceipt>,
    ) -> Result<(), String> {
        let (node_def, attempt_id, generation, ctx) = {
            let mut store = self.lock()?;
            let mut run = store.run(run_id)?;
            if run.control != RunControl::Running {
                return Ok(());
            }
            let ctx = expr::build_context(&run, None);
            let now = timestamp();
            let attempt_id = id("attempt")?;
            let node = run
                .nodes
                .iter_mut()
                .find(|n| n.node.id() == selected.node.id())
                .ok_or("Composite node was not found")?;
            if node.status != NodeStatus::Queued {
                return Ok(());
            }
            let generation = node.attempts.last().map_or(1, |a| a.generation + 1);
            node.status = NodeStatus::Running;
            node.error = None;
            node.attempts.push(Attempt {
                id: attempt_id.clone(),
                index: node.attempts.len() as u32 + 1,
                generation,
                status: NodeStatus::Running,
                session_id: None,
                created_at: now,
                updated_at: now,
                input_receipts: inherited.clone(),
                handoff: None,
                artifacts: Vec::new(),
                pending_approval: None,
                error: None,
                outputs: None,
                selected_branch: None,
                host_approved: true,
            });
            run.assignments_started += 1;
            let node_def = node.node.clone();
            derive_status(&mut run);
            store.save_run(
                &mut run,
                "node.composite_started",
                Some(selected.node.id()),
                Some(&attempt_id),
                "Composite loop or subworkflow node started",
            )?;
            (node_def, attempt_id, generation, ctx)
        };

        let result = {
            let mut pool = deterministic::McpSessionPool::default();
            match &node_def {
                WorkflowNode::Loop { .. } => {
                    self.execute_loop_host(&node_def, &attempt_id, &ctx, 1, &mut pool)
                }
                WorkflowNode::Subworkflow {
                    workflow_id,
                    scope,
                    input_mapping,
                    ..
                } => self.execute_subworkflow(
                    workflow_id,
                    scope,
                    input_mapping,
                    &attempt_id,
                    &ctx,
                    1,
                    &mut pool,
                ),
                _ => Err("Not a composite node".into()),
            }
        };

        let mut store = self.lock()?;
        let mut run = store.run(run_id)?;
        let Some(node) = run
            .nodes
            .iter_mut()
            .find(|n| n.node.id() == selected.node.id())
        else {
            return Ok(());
        };
        let on_error = node.node.on_error();
        let Some(attempt) = node.attempts.last_mut() else {
            return Ok(());
        };
        if attempt.id != attempt_id || attempt.generation != generation {
            return Ok(());
        }
        match result {
            Ok((handoff, outputs, mut receipts)) => {
                for r in inherited {
                    if !receipts.iter().any(|existing| existing.path == r.path) {
                        receipts.push(r);
                    }
                }
                attempt.handoff = Some(handoff);
                attempt.outputs = outputs;
                attempt.artifacts = receipts;
                attempt.status = NodeStatus::Complete;
                attempt.updated_at = timestamp();
                node.status = NodeStatus::Complete;
                node.error = None;
                derive_status(&mut run);
                store.save_run(
                    &mut run,
                    "node.composite_complete",
                    Some(selected.node.id()),
                    Some(&attempt_id),
                    "Composite loop or subworkflow node completed",
                )
            }
            Err(error) => {
                if on_error == ErrorBehavior::Continue {
                    let (handoff, outputs, receipts) =
                        deterministic::continue_on_error_outcome(&attempt_id, &error);
                    attempt.handoff = Some(handoff);
                    attempt.outputs = Some(outputs);
                    attempt.artifacts = receipts;
                    attempt.status = NodeStatus::Complete;
                    attempt.error = None;
                    attempt.updated_at = timestamp();
                    node.status = NodeStatus::Complete;
                    node.error = None;
                    derive_status(&mut run);
                    store.save_run(
                        &mut run,
                        "node.composite_recovered",
                        Some(selected.node.id()),
                        Some(&attempt_id),
                        "Composite node recovered via onError=continue",
                    )
                } else {
                    let err = error.chars().take(4000).collect::<String>();
                    attempt.status = NodeStatus::Failed;
                    attempt.error = Some(err.clone());
                    attempt.updated_at = timestamp();
                    node.status = NodeStatus::Failed;
                    node.error = Some(err.clone());
                    derive_status(&mut run);
                    store.save_run(
                        &mut run,
                        "node.composite_failed",
                        Some(selected.node.id()),
                        Some(&attempt_id),
                        &err,
                    )
                }
            }
        }
    }

    fn execute_sync_executor_step(
        &self,
        node: &WorkflowNode,
        attempt_id: &str,
        ctx: &serde_json::Value,
    ) -> Result<(Handoff, Option<serde_json::Value>, Vec<ArtifactReceipt>), String> {
        let binding = self.executor.resolve(&self.workspace, node)?;
        validate_binding(node, &binding)?;
        let mut request = ExecutionRequest {
            workspace_path: self.workspace.clone(),
            run_id: attempt_id.to_string(),
            node_id: node.id().to_string(),
            attempt_id: attempt_id.to_string(),
            generation: 1,
            node: node.clone(),
            binding,
            session_id: None,
            input_receipts: Vec::new(),
            upstream: Vec::new(),
            context: ctx.clone(),
        };
        let session_id = self.executor.prepare(&request)?;
        request.session_id = Some(session_id);
        self.executor.dispatch(&request)?;

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
        loop {
            match self.executor.inspect(&request)? {
                Observation::Completed(handoff) => {
                    let receipts = validation::handoff(&self.workspace, &request, &handoff)?;
                    let out = serde_json::json!({ "text": handoff.summary });
                    return Ok((handoff, Some(out), receipts));
                }
                Observation::ReviewCompleted { .. } => {
                    return Err("Thermal review submissions require a tracked workflow attempt".into());
                }
                Observation::CompletedWithOutputs {
                    handoff, outputs, ..
                } => {
                    let receipts = validation::handoff(&self.workspace, &request, &handoff)?;
                    return Ok((handoff, outputs, receipts));
                }
                Observation::Failed(err) => return Err(err),
                Observation::AwaitingApproval(approval) => {
                    let _ = self.executor.cancel(&request);
                    return Err(format!(
                        "Step '{}' requested interactive approval ({}) which is unsupported inside an inline subgraph/test call",
                        node.id(),
                        approval.action
                    ));
                }
                Observation::Unknown => {
                    let _ = self.executor.cancel(&request);
                    return Err("Step execution status became unknown".into());
                }
                Observation::Running => {
                    if std::time::Instant::now() >= deadline {
                        let _ = self.executor.cancel(&request);
                        return Err("Inline LLM/agent step timed out after 120 seconds".into());
                    }
                    std::thread::sleep(std::time::Duration::from_millis(200));
                }
            }
        }
    }

    fn execute_loop_host(
        &self,
        node: &WorkflowNode,
        attempt_id: &str,
        ctx: &serde_json::Value,
        depth: u32,
        pool: &mut deterministic::McpSessionPool,
    ) -> Result<(Handoff, Option<serde_json::Value>, Vec<ArtifactReceipt>), String> {
        if depth > 3 {
            return Err("Subgraph loop nesting exceeds maximum depth of 3".into());
        }
        let mut nested_pool = deterministic::McpSessionPool::default();
        deterministic::execute_loop_with_runner(
            &self.workspace,
            self.env.as_ref(),
            node,
            attempt_id,
            ctx,
            pool,
            &mut |body_node, sub_attempt, iter_ctx| match body_node {
                WorkflowNode::Llm { .. } | WorkflowNode::Agent { .. } => {
                    self.execute_sync_executor_step(body_node, sub_attempt, iter_ctx)
                }
                WorkflowNode::Subworkflow {
                    workflow_id,
                    scope,
                    input_mapping,
                    ..
                } => self.execute_subworkflow(
                    workflow_id,
                    scope,
                    input_mapping,
                    sub_attempt,
                    iter_ctx,
                    depth + 1,
                    &mut nested_pool,
                ),
                _ => Err(format!(
                    "Loop body node '{}' kind '{}' requires top-level workflow execution",
                    body_node.id(),
                    body_node.kind_name()
                )),
            },
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_subworkflow(
        &self,
        workflow_id: &str,
        scope: &str,
        input_mapping: &std::collections::BTreeMap<String, String>,
        attempt_id: &str,
        parent_ctx: &serde_json::Value,
        depth: u32,
        pool: &mut deterministic::McpSessionPool,
    ) -> Result<(Handoff, Option<serde_json::Value>, Vec<ArtifactReceipt>), String> {
        if depth > 3 {
            return Err("Subworkflow nesting exceeds maximum depth of 3".into());
        }
        let env = self
            .env
            .as_ref()
            .ok_or("Subworkflow nodes require an application environment")?;
        let lib = library::list(env, &self.workspace)?;
        let target = if scope == "builtin" {
            lib.builtin.into_iter().find(|w| w.id == workflow_id)
        } else {
            lib.project.into_iter().find(|w| w.id == workflow_id)
        }
        .ok_or_else(|| format!("Subworkflow '{workflow_id}' ({scope}) was not found"))?;

        let mut sub_inputs = target.definition.default_inputs.clone();
        for (k, tmpl) in input_mapping {
            let rendered = expr::render_json_value(&serde_json::Value::String(tmpl.clone()), parent_ctx)?;
            sub_inputs.insert(k.clone(), rendered);
        }
        let mut nodes_ctx = serde_json::Map::new();
        let mut statuses = std::collections::HashMap::<String, String>::new();
        let mut branches = std::collections::HashMap::<String, String>::new();
        let mut completed = std::collections::HashSet::new();
        let mut receipts = Vec::new();
        let mut seen_paths = std::collections::HashSet::new();
        let mut last_summary = String::new();

        while completed.len() < target.definition.nodes.len() {
            let before = completed.len();
            for node in &target.definition.nodes {
                if completed.contains(node.id()) {
                    continue;
                }
                if !node
                    .dependencies()
                    .iter()
                    .all(|d| completed.contains(d.as_str()))
                {
                    continue;
                }
                let skip_due_to_when = node.when().is_some_and(|w| {
                    statuses.get(&w.source_node).map(String::as_str) == Some("skipped")
                        || branches.get(&w.source_node).map(String::as_str) != Some(w.branch_id.as_str())
                });
                let skip_due_to_dep = !node.is_any_settled_join()
                    && node
                        .dependencies()
                        .iter()
                        .any(|d| statuses.get(d).map(String::as_str) == Some("skipped"));
                if skip_due_to_when || skip_due_to_dep {
                    statuses.insert(node.id().to_string(), "skipped".into());
                    nodes_ctx.insert(
                        node.id().to_string(),
                        serde_json::json!({ "status": "skipped", "outputs": {} }),
                    );
                    completed.insert(node.id().to_string());
                    continue;
                }
                let sub_ctx = serde_json::json!({
                    "inputs": sub_inputs,
                    "nodes": nodes_ctx,
                });
                let sub_attempt = format!("{attempt_id}-sub-{}", node.id());
                let (h, o, rs, chosen_branch) = match node {
                    WorkflowNode::Template {
                        template: TemplateKind::Join,
                        ..
                    } => {
                        let summary = node
                            .dependencies()
                            .iter()
                            .filter_map(|d| nodes_ctx.get(d).and_then(|v| v.pointer("/handoff/summary")).and_then(|s| s.as_str()))
                            .collect::<Vec<_>>()
                            .join("\n\n");
                        let h = Handoff {
                            protocol: "matscope.expert.result".into(),
                            schema_version: 1,
                            assignment_id: sub_attempt,
                            status: HandoffStatus::Complete,
                            summary,
                            evidence: Vec::new(),
                            artifacts: Vec::new(),
                            limitations: Vec::new(),
                        };
                        (h, Some(serde_json::json!({})), Vec::new(), None)
                    }
                    WorkflowNode::Template { .. } | WorkflowNode::IfElse { .. } => {
                        let (h, o, branch) = deterministic::execute_inline(node, &sub_attempt, &sub_ctx)?;
                        let mut map_out = o.unwrap_or_else(|| serde_json::json!({}));
                        if let (Some(b), Some(obj)) = (&branch, map_out.as_object_mut()) {
                            obj.insert("selectedBranch".into(), serde_json::Value::String(b.clone()));
                        }
                        (h, Some(map_out), Vec::new(), branch)
                    }
                    WorkflowNode::Code { .. }
                    | WorkflowNode::Http { .. }
                    | WorkflowNode::Tool { .. } => {
                        let (h, o, rs) = deterministic::execute_async_node_with_pool(
                            &self.workspace,
                            Some(env),
                            node,
                            &sub_attempt,
                            &sub_ctx,
                            Some(pool),
                        )?;
                        (h, o, rs, None)
                    }
                    WorkflowNode::Loop { .. } => {
                        let (h, o, rs) = self.execute_loop_host(
                            node,
                            &sub_attempt,
                            &sub_ctx,
                            depth + 1,
                            pool,
                        )?;
                        (h, o, rs, None)
                    }
                    WorkflowNode::Subworkflow {
                        workflow_id: inner_id,
                        scope: inner_scope,
                        input_mapping: inner_map,
                        ..
                    } => {
                        let (h, o, rs) = self.execute_subworkflow(
                            inner_id,
                            inner_scope,
                            inner_map,
                            &sub_attempt,
                            &sub_ctx,
                            depth + 1,
                            pool,
                        )?;
                        (h, o, rs, None)
                    }
                    WorkflowNode::Llm { .. } | WorkflowNode::Agent { .. } => {
                        let (h, o, rs) = self.execute_sync_executor_step(node, &sub_attempt, &sub_ctx)?;
                        (h, o, rs, None)
                    }
                    WorkflowNode::HumanGate { .. } => {
                        return Err(format!(
                            "Subworkflow node '{}' kind 'human_gate' requires top-level run orchestration",
                            node.id()
                        ));
                    }
                };
                last_summary = h.summary.clone();
                for r in rs {
                    if seen_paths.insert(r.path.clone()) {
                        receipts.push(r);
                    }
                }
                if let Some(b) = &chosen_branch {
                    branches.insert(node.id().to_string(), b.clone());
                }
                statuses.insert(node.id().to_string(), "complete".into());
                nodes_ctx.insert(
                    node.id().to_string(),
                    serde_json::json!({
                        "status": "complete",
                        "outputs": o.unwrap_or(serde_json::Value::Null),
                        "handoff": h,
                        "selectedBranch": chosen_branch,
                    }),
                );
                completed.insert(node.id().to_string());
            }
            if completed.len() == before {
                return Err("Subworkflow failed to make progress".into());
            }
        }

        let artifacts: Vec<String> = receipts.iter().map(|r| r.path.clone()).collect();
        let handoff = Handoff {
            protocol: "matscope.expert.result".into(),
            schema_version: 1,
            assignment_id: attempt_id.to_string(),
            status: HandoffStatus::Complete,
            summary: if last_summary.is_empty() {
                format!("Subworkflow '{workflow_id}' completed.")
            } else {
                last_summary
            },
            evidence: artifacts
                .iter()
                .map(|p| Evidence::Artifact {
                    path: p.clone(),
                    description: format!("Subworkflow '{workflow_id}' output artifact"),
                })
                .collect(),
            artifacts,
            limitations: Vec::new(),
        };
        Ok((handoff, Some(serde_json::json!({ "nodes": nodes_ctx })), receipts))
    }

    /// Execute one workflow node in isolation with explicit sample upstream context.
    /// Side-effecting nodes (`code`, `http`, `tool`) require `approved = true`,
    /// returning `needs_approval` with `pendingApproval` details when `approved = false`.
    pub fn test_node(
        &self,
        definition: &Definition,
        node_id: &str,
        runtime_inputs: Option<serde_json::Map<String, serde_json::Value>>,
        prior_outputs: Option<serde_json::Map<String, serde_json::Value>>,
        approved: bool,
    ) -> Result<serde_json::Value, String> {
        validation::definition(definition)?;
        let node = definition
            .nodes
            .iter()
            .find(|n| n.id() == node_id)
            .ok_or_else(|| format!("Node '{node_id}' was not found"))?;
        let mut inputs = definition.default_inputs.clone();
        for field in &definition.inputs_schema {
            if !inputs.contains_key(&field.key) {
                if let Some(default_val) = &field.default_value {
                    inputs.insert(field.key.clone(), default_val.clone());
                }
            }
        }
        if let Some(supplied) = runtime_inputs {
            for (k, v) in supplied {
                inputs.insert(k, v);
            }
        }
        let mut nodes_map = serde_json::Map::new();
        if let Some(prior) = prior_outputs {
            for (k, v) in prior {
                let entry = if v.as_object().is_some_and(|m| m.contains_key("outputs")) {
                    v
                } else {
                    serde_json::json!({ "status": "complete", "outputs": v })
                };
                nodes_map.insert(k, entry);
            }
        }
        let ctx = serde_json::json!({
            "inputs": inputs,
            "nodes": nodes_map,
        });
        if !approved {
            if let Some(approval) = deterministic::approval_requirement(node, &ctx)? {
                return Ok(serde_json::json!({
                    "status": "needs_approval",
                    "pendingApproval": approval,
                }));
            }
        }
        let attempt_id = id("test")?;
        let mut pool = deterministic::McpSessionPool::default();
        let (handoff, outputs, receipts, selected_branch) = match node {
            WorkflowNode::Template {
                template: TemplateKind::Join,
                ..
            } => {
                let mut combined = serde_json::Map::new();
                for dep in node.dependencies() {
                    if let Some(out) = nodes_map.get(dep).and_then(|v| v.get("outputs")) {
                        combined.insert(dep.clone(), out.clone());
                    }
                }
                let h = Handoff {
                    protocol: "matscope.expert.result".into(),
                    schema_version: 1,
                    assignment_id: attempt_id,
                    status: HandoffStatus::Complete,
                    summary: format!("Joined {} upstream node output(s).", combined.len()),
                    evidence: Vec::new(),
                    artifacts: Vec::new(),
                    limitations: Vec::new(),
                };
                (h, Some(serde_json::Value::Object(combined)), Vec::new(), None)
            }
            WorkflowNode::Template { .. } | WorkflowNode::IfElse { .. } => {
                let (h, o, b) = deterministic::execute_inline(node, &attempt_id, &ctx)?;
                (h, o, Vec::new(), b)
            }
            WorkflowNode::Code { .. }
            | WorkflowNode::Http { .. }
            | WorkflowNode::Tool { .. } => {
                let (h, o, rs) = deterministic::execute_async_node_with_pool(
                    &self.workspace,
                    self.env.as_ref(),
                    node,
                    &attempt_id,
                    &ctx,
                    Some(&mut pool),
                )?;
                (h, o, rs, None)
            }
            WorkflowNode::Loop { .. } => {
                let (h, o, rs) =
                    self.execute_loop_host(node, &attempt_id, &ctx, 1, &mut pool)?;
                (h, o, rs, None)
            }
            WorkflowNode::Subworkflow {
                workflow_id,
                scope,
                input_mapping,
                ..
            } => {
                let (h, o, rs) = self.execute_subworkflow(
                    workflow_id,
                    scope,
                    input_mapping,
                    &attempt_id,
                    &ctx,
                    1,
                    &mut pool,
                )?;
                (h, o, rs, None)
            }
            WorkflowNode::Llm { .. } | WorkflowNode::Agent { .. } => {
                let (h, o, rs) = self.execute_sync_executor_step(node, &attempt_id, &ctx)?;
                (h, o, rs, None)
            }
            WorkflowNode::HumanGate { .. } => {
                return Err("Human gate nodes require operator interaction inside a workflow run".into());
            }
        };
        Ok(serde_json::json!({
            "status": "complete",
            "outputs": outputs,
            "selectedBranch": selected_branch,
            "handoff": handoff,
            "artifacts": receipts,
        }))
    }

    fn block_node(&self, run_id: &str, node_id: &str, error: &str) -> Result<(), String> {
        let mut store = self.lock()?;
        let mut run = store.run(run_id)?;
        let node = run
            .nodes
            .iter_mut()
            .find(|n| n.node.id() == node_id)
            .ok_or("Node was not found")?;
        if node.status != NodeStatus::Queued {
            return Ok(());
        }
        node.status = NodeStatus::Blocked;
        node.error = Some(error.chars().take(4000).collect());
        derive_status(&mut run);
        store.save_run(&mut run, "node.blocked", Some(node_id), None, error)
    }

    fn refresh_status(&self, run_id: &str) -> Result<(), String> {
        let mut store = self.lock()?;
        let mut run = store.run(run_id)?;
        let before = run.status.clone();
        derive_status(&mut run);
        if before == run.status {
            return Ok(());
        }
        store.save_run(
            &mut run,
            "run.settled",
            None,
            None,
            "Workflow state follows validated node outcomes and control intent",
        )
    }
}

fn validate_binding(node: &WorkflowNode, binding: &ExecutionBinding) -> Result<(), String> {
    match node {
        WorkflowNode::Agent {
            expert_id, model, ..
        } => {
            if binding.expert_id != *expert_id
                || binding.model_id.trim().is_empty()
                || binding.configuration_fingerprint.is_empty()
                || binding.profile_revision.is_empty()
                || binding.runtime_version.is_empty()
            {
                return Err("Executor did not resolve a complete matching expert/model binding".into());
            }
            if let ModelPolicy::Pinned { model_id, variant } = model {
                if &binding.model_id != model_id || &binding.variant != variant {
                    return Err("Executor did not honor the explicit model/variant selection".into());
                }
            }
        }
        WorkflowNode::Llm { model, .. } => {
            if binding.model_id.trim().is_empty()
                || binding.configuration_fingerprint.is_empty()
                || binding.runtime_version.is_empty()
            {
                return Err("Executor did not resolve a complete LLM model binding".into());
            }
            if let ModelPolicy::Pinned { model_id, variant } = model {
                if &binding.model_id != model_id || &binding.variant != variant {
                    return Err("Executor did not honor the explicit model/variant selection".into());
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn derive_status(run: &mut Snapshot) {
    let active = run.nodes.iter().any(|n| n.status.active());
    let uncertain = run
        .nodes
        .iter()
        .any(|n| n.status == NodeStatus::RecoveryRequired);
    run.status = if uncertain {
        RunStatus::RecoveryRequired
    } else if run.control == RunControl::Cancelled {
        if active {
            RunStatus::Cancelling
        } else {
            RunStatus::Cancelled
        }
    } else if run.nodes.iter().all(|n| n.status.settled_success()) {
        RunStatus::Complete
    } else if run.control == RunControl::Paused {
        if active {
            RunStatus::Pausing
        } else {
            RunStatus::Paused
        }
    } else if !active && run.nodes.iter().all(|n| n.status != NodeStatus::Queued) {
        RunStatus::Failed
    } else {
        RunStatus::Running
    };
}

fn request_for(workspace: &Path, run: &Snapshot, node_id: &str) -> Option<ExecutionRequest> {
    let node = run.nodes.iter().find(|n| n.node.id() == node_id)?;
    let attempt = node.attempts.last()?;
    Some(ExecutionRequest {
        workspace_path: workspace.to_path_buf(),
        run_id: run.run_id.clone(),
        node_id: node_id.into(),
        attempt_id: attempt.id.clone(),
        generation: attempt.generation,
        node: node.node.clone(),
        binding: node.binding.clone()?,
        session_id: attempt.session_id.clone(),
        input_receipts: attempt.input_receipts.clone(),
        upstream: node
            .node
            .dependencies()
            .iter()
            .filter_map(|dep| {
                run.nodes
                    .iter()
                    .find(|n| n.node.id() == dep)
                    .and_then(|n| n.attempts.last())
                    .and_then(|a| a.handoff.clone())
            })
            .collect(),
        context: expr::build_context(run, None),
    })
}

fn active_requests(workspace: &Path, run: &Snapshot) -> Vec<ExecutionRequest> {
    run.nodes
        .iter()
        .filter(|n| n.status.active() || n.status == NodeStatus::RecoveryRequired)
        .filter_map(|n| request_for(workspace, run, n.node.id()))
        .collect()
}

fn matching_node<'a>(
    run: &'a mut Snapshot,
    request: &ExecutionRequest,
) -> Option<&'a mut NodeExecution> {
    let node = run
        .nodes
        .iter_mut()
        .find(|n| n.node.id() == request.node_id)?;
    let attempt = node.attempts.last()?;
    if attempt.id != request.attempt_id || attempt.generation != request.generation {
        return None;
    }
    Some(node)
}

fn matching_node_ref<'a>(run: &'a Snapshot, request: &ExecutionRequest) -> Option<&'a NodeExecution> {
    run.nodes.iter().find(|node| node.node.id() == request.node_id
        && node.attempts.last().is_some_and(|attempt| attempt.id == request.attempt_id && attempt.generation == request.generation))
}

fn requeue_blocked_nodes(run: &mut Snapshot) {
    for node in &mut run.nodes {
        if node.status == NodeStatus::Blocked && node.attempts.is_empty() {
            node.status = NodeStatus::Queued;
            node.error = None;
        }
    }
}

fn validated_upstream_receipts(
    workspace: &Path,
    run: &Snapshot,
    selected: &NodeExecution,
) -> Result<Vec<ArtifactReceipt>, String> {
    let any_settled = selected.node.is_any_settled_join();
    let mut receipts: Vec<ArtifactReceipt> = Vec::new();
    for dependency in selected.node.dependencies() {
        let Some(node) = run.nodes.iter().find(|n| n.node.id() == dependency) else {
            return Err("Dependency is missing".into());
        };
        if node.status == NodeStatus::Skipped && any_settled {
            continue;
        }
        if node.status != NodeStatus::Complete {
            return Err("Dependency is not complete".into());
        }
        let attempt = node.attempts.last().ok_or("Dependency has no outcome")?;
        for receipt in attempt
            .artifacts
            .iter()
            .chain(attempt.input_receipts.iter())
        {
            if validation::artifact(workspace, &receipt.path)? != *receipt {
                return Err(format!(
                    "Validated dependency artifact changed: {}",
                    receipt.path
                ));
            }
            if !receipts.iter().any(|r| r.path == receipt.path) {
                receipts.push(receipt.clone());
            }
        }
    }
    Ok(receipts)
}

#[cfg(test)]
mod tests;
