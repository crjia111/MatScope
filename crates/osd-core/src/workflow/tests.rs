use super::*;
use std::collections::HashMap;
use std::sync::atomic::AtomicU32;

struct SchedulerFixture;
impl WorkflowScheduler for SchedulerFixture {
    fn engine(&self) -> &str {
        "fixture"
    }
    fn source_revision(&self) -> Option<&str> {
        None
    }
    fn health(&self) -> Result<(), String> {
        Ok(())
    }
    fn validate_definition(&self, _: &Definition, _: &Path) -> Result<(), String> {
        Ok(())
    }
    fn decide(&self, snapshot: &Snapshot, capacity: usize) -> Result<evoflow::Decision, String> {
        let mut skipped = Vec::new();
        let mut blocked = Vec::new();
        let mut ready = Vec::new();
        for node in &snapshot.nodes {
            if node.status != NodeStatus::Queued {
                continue;
            }
            if deterministic::should_skip_node(snapshot, node).is_some() {
                skipped.push(node.node.id().to_owned());
                continue;
            }
            let any_settled = node.node.is_any_settled_join();
            let deps = node.node.dependencies();
            let has_unsuccessful = deps.iter().any(|dependency| {
                snapshot.nodes.iter().any(|other| {
                    other.node.id() == dependency && other.status.unsuccessful()
                })
            });
            if has_unsuccessful {
                blocked.push(node.node.id().to_owned());
                continue;
            }
            let all_settled = deps.iter().all(|dependency| {
                snapshot.nodes.iter().any(|other| {
                    other.node.id() == dependency
                        && (other.status == NodeStatus::Complete
                            || (any_settled && other.status == NodeStatus::Skipped))
                })
            });
            if all_settled && ready.len() < capacity {
                ready.push(node.node.id().to_owned());
            }
        }
        Ok(evoflow::Decision {
            schema_version: 1,
            engine: "fixture".into(),
            source_revision: String::new(),
            ready,
            blocked,
            skipped,
        })
    }
}

fn open_host(
    workspace: &Path,
    executor: Arc<dyn WorkflowExecutor>,
) -> Result<Arc<WorkflowHost>, String> {
    WorkflowHost::open(workspace, executor, Arc::new(SchedulerFixture))
}

struct Fixture {
    path: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(id("matscope-workflow-test").unwrap());
        std::fs::create_dir_all(path.join("results")).unwrap();
        Self { path }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if self.path.parent() == Some(std::env::temp_dir().as_path())
            && self
                .path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("matscope-workflow-test-")
        {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

#[derive(Default)]
struct Executor {
    model: Mutex<String>,
    requests: Mutex<HashMap<String, ExecutionRequest>>,
    observations: Mutex<HashMap<String, Observation>>,
    prepares: AtomicU32,
    dispatches: AtomicU32,
    cancellations: AtomicU32,
    lose_ack: AtomicBool,
    auto_complete: AtomicBool,
    recover_thermal_review: AtomicBool,
    dispatch_pause: Mutex<Option<(std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>)>>,
}

impl Executor {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            model: Mutex::new("lab/model".into()),
            ..Self::default()
        })
    }
    fn request(&self, node: &str) -> ExecutionRequest {
        self.requests.lock().unwrap()[node].clone()
    }
    fn complete(&self, node: &str) {
        let request = self.request(node);
        let path = format!("results/{node}.txt");
        std::fs::write(
            request.workspace_path.join(&path),
            format!("{node}:{}", request.attempt_id),
        )
        .unwrap();
        let value = Handoff {
            protocol: "matscope.expert.result".into(),
            schema_version: 1,
            assignment_id: request.attempt_id.clone(),
            status: HandoffStatus::Complete,
            summary: format!("Verified {node}"),
            evidence: vec![Evidence::Artifact {
                path: path.clone(),
                description: "Measured evidence".into(),
            }],
            artifacts: vec![path],
            limitations: vec!["Fixture only".into()],
        };
        self.observations
            .lock()
            .unwrap()
            .insert(node.into(), Observation::Completed(value));
    }
}

impl WorkflowExecutor for Executor {
    fn resolve(&self, _: &Path, node: &WorkflowNode) -> Result<ExecutionBinding, String> {
        let (expert_id, model) = match node {
            WorkflowNode::Agent {
                expert_id, model, ..
            } => (expert_id.clone(), model),
            WorkflowNode::Llm { model, .. } => ("build".to_string(), model),
            _ => return Err("Not an agent or llm".into()),
        };
        let (model_id, variant) = match model {
            ModelPolicy::InheritExpert => (self.model.lock().unwrap().clone(), None),
            ModelPolicy::Pinned { model_id, variant } => (model_id.clone(), variant.clone()),
        };
        if model_id == "disabled" {
            return Err("Disabled model".into());
        }
        Ok(ExecutionBinding {
            expert_id: expert_id.clone(),
            configuration_fingerprint: format!("config-{model_id}"),
            model_id,
            variant,
            profile_revision: "profile-1".into(),
            runtime_version: "2.2.5".into(),
        })
    }
    fn prepare(&self, request: &ExecutionRequest) -> Result<String, String> {
        self.prepares.fetch_add(1, Ordering::SeqCst);
        Ok(format!("session-{}", request.attempt_id))
    }
    fn dispatch(&self, request: &ExecutionRequest) -> Result<(), String> {
        assert!(request.session_id.is_some());
        if let Some((entered, release)) = self.dispatch_pause.lock().unwrap().take() {
            entered.send(()).unwrap();
            release
                .recv_timeout(std::time::Duration::from_secs(3))
                .unwrap();
        }
        self.dispatches.fetch_add(1, Ordering::SeqCst);
        self.requests
            .lock()
            .unwrap()
            .insert(request.node_id.clone(), request.clone());
        self.observations
            .lock()
            .unwrap()
            .insert(request.node_id.clone(), Observation::Running);
        if self.lose_ack.load(Ordering::SeqCst) {
            Err("Acknowledgement lost".into())
        } else {
            Ok(())
        }
    }
    fn inspect(&self, request: &ExecutionRequest) -> Result<Observation, String> {
        if self.auto_complete.load(Ordering::SeqCst) {
            self.complete(&request.node_id);
        }
        if self.lose_ack.load(Ordering::SeqCst) {
            return Ok(Observation::Unknown);
        }
        Ok(self
            .observations
            .lock()
            .unwrap()
            .get(&request.node_id)
            .cloned()
            .unwrap_or(Observation::Unknown))
    }
    fn recover_review(&self, request: &ExecutionRequest) -> Option<(Handoff, ArtifactReceipt)> {
        self.recover_thermal_review.load(Ordering::SeqCst)
            .then(|| thermal::review_handoff(request).ok()).flatten()
    }
    fn cancel(&self, request: &ExecutionRequest) -> Result<(), String> {
        self.cancellations.fetch_add(1, Ordering::SeqCst);
        self.observations.lock().unwrap().insert(
            request.node_id.clone(),
            Observation::Failed("Cancelled by user".into()),
        );
        Ok(())
    }
}

#[test]
fn thermal_review_retry_reuses_the_verified_attempt_without_dispatching() {
    let fixture = Fixture::new();
    let executor = Executor::new();
    let host = open_host(&fixture.path, executor.clone()).unwrap();
    let input = "results/research/thermal-fixture/data/summary.json";
    let review = "results/research/thermal-fixture/data-review.json";
    std::fs::create_dir_all(fixture.path.join(input).parent().unwrap()).unwrap();
    std::fs::write(fixture.path.join(input), r#"{"formulas":["SiC"],"known_formulas":["SiC"],"database_candidates":[{"source":"mp","source_id":"mp-1"}]}"#).unwrap();
    std::fs::write(fixture.path.join(review), r#"{"formulas":["Si2C"],"rationale":{"Si2C":"Checked the source receipt"},"evidence":{"Si2C":[{"source":"mp","id":"mp-1"}]}}"#).unwrap();
    let definition = serde_json::from_value(serde_json::json!({
        "schemaVersion":2, "title":"Thermal review recovery", "goal":"Verify the review",
        "defaultInputs":{"workflowKey":"thermal-fixture"},
        "nodes":[{"kind":"agent","id":"data-review","expertId":"materials-data",
            "goal":"Review data","model":{"kind":"inherit-expert"},
            "inputs":[{"path":input,"description":"Data summary"}],
            "outputContract":{"artifacts":[review],"requireEvidence":true}}]
    })).unwrap();
    let run = host.start_temporary_bound(definition, "review-fixture", None, Some(ThermalCompletion {
        session_id: "session-primary".into(), primary_agent: "build".into(), delivered: false,
    })).unwrap();
    host.poll_once().unwrap();
    let request = executor.request("data-review");
    let session = request.session_id.as_deref().unwrap();
    assert!(host.review_request(&run.run_id, "data-review", "attempt-wrong", session).is_err());
    assert!(host.review_request(&run.run_id, "data-review", &request.attempt_id, "session-wrong").is_err());
    assert!(host.review_request(&run.run_id, "data-review", &request.attempt_id, session).unwrap().1.is_none());
    host.observe(&request, Observation::Failed(crate::workflow_runtime::INVALID_EXPERT_HANDOFF.into())).unwrap();
    executor.recover_thermal_review.store(true, Ordering::SeqCst);
    let recovered = host.control(&run.run_id, ControlCommand::Retry { node_id: "data-review".into() }).unwrap();
    assert_eq!(recovered.status, RunStatus::Complete);
    assert_eq!(recovered.nodes[0].attempts.len(), 1);
    assert_eq!(executor.dispatches.load(Ordering::SeqCst), 1);
    let (_, receipt) = host.review_request(&run.run_id, "data-review", &request.attempt_id, session).unwrap();
    assert_eq!(receipt.unwrap().path, review);
    assert!(host.events_after(&run.run_id, 0).unwrap().iter().any(|event| event.kind == "node.review_recovered"));
}

#[test]
fn thermal_reruns_start_with_fresh_nodes_and_paths_and_deduplicate_one_submission() {
    let fixture = Fixture::new();
    let host = open_host(&fixture.path, Executor::new()).unwrap();
    let brief = serde_json::from_value(serde_json::json!({
        "query":"Rank SiC","required_elements":["Si","C"],"formulas":["SiC"],
        "target":{"kind":"point","value":10},"temperature_k":400,"pressure_gpa":1,
        "finite_temperature":true
    })).unwrap();
    let definition = thermal::definition(brief, "first-thermal", "guide").unwrap();
    let original = host.start_temporary_bound(definition, "first-thermal", None, Some(ThermalCompletion {
        session_id: "session-primary".into(), primary_agent: "build".into(), delivered: false,
    })).unwrap();
    assert!(host.restart_thermal_research(&original.run_id, "restart-1", "guide").is_err());
    host.poll_once().unwrap();
    host.control(&original.run_id, ControlCommand::Cancel).unwrap();
    let first = host.restart_thermal_research(&original.run_id, "restart-1", "guide").unwrap();
    let duplicate = host.restart_thermal_research(&original.run_id, "restart-1", "guide").unwrap();
    let second = host.restart_thermal_research(&original.run_id, "restart-2", "guide").unwrap();
    assert_eq!(first.run_id, duplicate.run_id);
    assert_ne!(first.run_id, second.run_id);
    assert_ne!(first.inputs["workflowKey"], original.inputs["workflowKey"]);
    assert_ne!(first.inputs["workflowKey"], second.inputs["workflowKey"]);
    assert_eq!(first.inputs["brief"], original.inputs["brief"]);
    assert_eq!(first.nodes.len(), 10);
    assert_eq!(first.assignments_started, 0);
    assert!(first.parent_run_id.is_none() && first.approved_leases.is_empty());
    assert!(first.nodes.iter().all(|node| node.status == NodeStatus::Queued
        && node.attempts.is_empty() && node.reused_from.is_none()));
    assert_eq!(host.list_runs().unwrap().len(), 3);
    host.poll_once().unwrap();
    let first = host.inspect(&first.run_id).unwrap();
    let awaiting_approval: Vec<_> = first.nodes.iter().filter(|node| node.status == NodeStatus::AwaitingApproval)
        .map(|node| node.node.id()).collect();
    assert_eq!(awaiting_approval, ["literature", "data"]);
}

#[test]
fn thermal_report_is_ready_when_the_requested_experiment_has_no_candidates() {
    let fixture = Fixture::new();
    let host = open_host(&fixture.path, Executor::new()).unwrap();
    let brief = serde_json::from_value(serde_json::json!({
        "query":"Rank SiC","required_elements":["Si","C"],"formulas":["SiC"],
        "target":{"kind":"point","value":10},"experiment":true
    })).unwrap();
    let definition = thermal::definition(brief, "thermal-no-candidates", "guide").unwrap();
    let mut run = host.start_temporary_bound(definition, "thermal-no-candidates", None, Some(ThermalCompletion {
        session_id: "session-primary".into(), primary_agent: "build".into(), delivered: false,
    })).unwrap();
    for node in run.nodes.iter_mut().take_while(|node| node.node.id() != "experiment-choice") {
        node.status = NodeStatus::Complete;
        node.attempts.push(Attempt {
            id: format!("attempt-{}", node.node.id()), index: 1, generation: 1,
            status: NodeStatus::Complete, session_id: None, created_at: 0, updated_at: 0,
            input_receipts: Vec::new(), artifacts: Vec::new(), pending_approval: None, error: None,
            handoff: Some(Handoff {
                protocol: "matscope.expert.result".into(), schema_version: 1,
                assignment_id: format!("attempt-{}", node.node.id()), status: HandoffStatus::Complete,
                summary: "Fixture outcome".into(), evidence: Vec::new(), artifacts: Vec::new(), limitations: Vec::new(),
            }),
            outputs: (node.node.id() == "compare").then(|| serde_json::json!({"has_candidates":false})),
            selected_branch: None, host_approved: true,
        });
    }
    host.lock().unwrap().save_run(&mut run, "test.outcomes", None, None, "Screening fixture").unwrap();
    host.poll_once().unwrap();
    let run = host.inspect(&run.run_id).unwrap();
    let status = |id| run.nodes.iter().find(|node| node.node.id() == id).unwrap().status.clone();
    assert_eq!(status("experiment-expert"), NodeStatus::Skipped);
    assert_eq!(status("experiment"), NodeStatus::Skipped);
    assert_eq!(status("evidence-join"), NodeStatus::Complete);
    assert_eq!(status("report"), NodeStatus::AwaitingApproval);
}

fn graph() -> Definition {
    let agent = |id: &str| WorkflowNode::Agent {
        id: id.into(),
        expert_id: "materials-data".into(),
        goal: format!("Examine evidence {id}"),
        model: ModelPolicy::InheritExpert,
        depends_on: vec![],
        when: None,
        skills: vec![],
        inputs: vec![],
        viewpoint: None,
        output_contract: OutputContract {
            artifacts: vec![format!("results/{id}.txt")],
            require_evidence: true,
        },
        on_error: ErrorBehavior::Fail,
        retry_policy: None,
    };
    Definition {
        schema_version: 1,
        canvas: None,
        title: "Two branches".into(),
        goal: "Compare research evidence".into(),
        inputs_schema: Vec::new(),
        default_inputs: serde_json::Map::new(),
        nodes: vec![
            agent("a"),
            agent("b"),
            WorkflowNode::Template {
                id: "join".into(),
                depends_on: vec!["a".into(), "b".into()],
                when: None,
                template: TemplateKind::Join,
                join_mode: JoinMode::All,
                source: None,
                on_error: ErrorBehavior::Fail,
                retry_policy: None,
            },
        ],
        limits: WorkflowLimits::default(),
    }
}

fn start(host: &WorkflowHost, graph: Definition) -> Snapshot {
    let draft = host.create_draft(graph).unwrap();
    let revision = host.publish(&draft.id, draft.revision).unwrap();
    host.start(&revision.id, &id("request").unwrap()).unwrap()
}

#[test]
fn temporary_workflows_run_without_creating_library_drafts_and_preserve_start_identity() {
    let fixture = Fixture::new();
    let host = open_host(&fixture.path, Executor::new()).unwrap();
    let request = id("request").unwrap();
    let run = host.start_temporary(graph(), &request).unwrap();
    assert_eq!(run.engine, "fixture");
    assert!(host.list_drafts().unwrap().is_empty());
    assert_eq!(
        host.start_temporary(graph(), &request).unwrap().run_id,
        run.run_id
    );
    let mut edited = graph();
    edited.title = "Edited workflow".into();
    assert!(host.start_temporary(edited, &request).is_err());
}

#[test]
fn historical_engines_require_explicit_fork_and_never_dispatch_new_work() {
    let fixture = Fixture::new();
    let executor = Executor::new();
    let host = open_host(&fixture.path, executor.clone()).unwrap();
    let run = host
        .start_temporary(graph(), &id("request").unwrap())
        .unwrap();
    {
        let store = host.lock().unwrap();
        let mut old = store.run(&run.run_id).unwrap();
        old.engine = "matscope-local".into();
        store
            .connection
            .execute(
                "UPDATE workflow_runs SET json=?1 WHERE id=?2",
                params![serde_json::to_string(&old).unwrap(), run.run_id],
            )
            .unwrap();
    }
    drop(host);
    let host = open_host(&fixture.path, executor.clone()).unwrap();
    let old = host.inspect(&run.run_id).unwrap();
    assert_eq!(old.control, RunControl::Paused);
    assert!(old.scheduler_error.is_some());
    assert!(host.control(&run.run_id, ControlCommand::Resume).is_err());
    host.poll_once().unwrap();
    assert_eq!(executor.dispatches.load(Ordering::SeqCst), 0);
    let new = host
        .fork_run(
            &run.run_id,
            &run.revision_id,
            &id("request").unwrap(),
            false,
        )
        .unwrap();
    assert_eq!(new.engine, "fixture");
    assert_eq!(new.parent_run_id.as_deref(), Some(run.run_id.as_str()));
}

#[test]
fn two_branches_wait_for_validated_outputs_and_join_without_a_model_call() {
    let fixture = Fixture::new();
    let executor = Executor::new();
    let host = open_host(&fixture.path, executor.clone()).unwrap();
    let run = start(&host, graph());
    host.poll_once().unwrap();
    assert_eq!(executor.dispatches.load(Ordering::SeqCst), 2);
    assert_eq!(
        host.inspect(&run.run_id).unwrap().nodes[2].status,
        NodeStatus::Queued
    );
    executor.complete("a");
    host.poll_once().unwrap();
    assert_eq!(
        host.inspect(&run.run_id).unwrap().nodes[2].status,
        NodeStatus::Queued
    );
    executor.complete("b");
    host.poll_once().unwrap();
    let complete = host.inspect(&run.run_id).unwrap();
    assert_eq!(complete.status, RunStatus::Complete);
    assert_eq!(
        complete.nodes[2].attempts[0]
            .handoff
            .as_ref()
            .unwrap()
            .summary,
        "Verified a\n\nVerified b"
    );
    assert_eq!(complete.nodes[2].attempts[0].artifacts.len(), 2);
    assert_eq!(executor.dispatches.load(Ordering::SeqCst), 2);
    let events = host.events_after(&run.run_id, 0).unwrap();
    assert_eq!(events.first().unwrap().kind, "run.started");
    assert!(host
        .events_after(&run.run_id, events.last().unwrap().sequence)
        .unwrap()
        .is_empty());
}

#[test]
fn failed_branch_blocks_join_and_explicit_retry_rejects_stale_outcomes() {
    let fixture = Fixture::new();
    let executor = Executor::new();
    let host = open_host(&fixture.path, executor.clone()).unwrap();
    let run = start(&host, graph());
    host.poll_once().unwrap();
    let stale = executor.request("a");
    executor.observations.lock().unwrap().insert(
        "a".into(),
        Observation::Failed("Measurement unavailable".into()),
    );
    executor.complete("b");
    host.poll_once().unwrap();
    assert_eq!(host.inspect(&run.run_id).unwrap().status, RunStatus::Failed);
    assert_eq!(
        host.inspect(&run.run_id).unwrap().nodes[2].status,
        NodeStatus::Blocked
    );
    host.control(
        &run.run_id,
        ControlCommand::Retry {
            node_id: "a".into(),
        },
    )
    .unwrap();
    host.poll_once().unwrap();
    assert_eq!(executor.dispatches.load(Ordering::SeqCst), 3);
    let late = Handoff {
        protocol: "matscope.expert.result".into(),
        schema_version: 1,
        assignment_id: stale.attempt_id.clone(),
        status: HandoffStatus::Complete,
        summary: "Late result".into(),
        evidence: vec![],
        artifacts: vec![],
        limitations: vec![],
    };
    host.observe(&stale, Observation::Completed(late)).unwrap();
    let pending = host.inspect(&run.run_id).unwrap();
    assert_eq!(pending.nodes[0].status, NodeStatus::Running);
    assert_eq!(pending.nodes[0].attempts.len(), 2);
    assert_eq!(pending.nodes[0].attempts[1].generation, 2);
    executor.complete("a");
    host.poll_once().unwrap();
    assert_eq!(
        host.inspect(&run.run_id).unwrap().status,
        RunStatus::Complete
    );
}

#[test]
fn lost_acknowledgement_survives_restart_without_duplicate_dispatch() {
    let fixture = Fixture::new();
    let executor = Executor::new();
    executor.lose_ack.store(true, Ordering::SeqCst);
    let host = open_host(&fixture.path, executor.clone()).unwrap();
    let run = start(&host, graph());
    host.poll_once().unwrap();
    assert_eq!(executor.dispatches.load(Ordering::SeqCst), 1);
    assert_eq!(
        host.inspect(&run.run_id).unwrap().status,
        RunStatus::RecoveryRequired
    );
    assert!(host
        .control(
            &run.run_id,
            ControlCommand::Retry {
                node_id: "a".into()
            }
        )
        .is_err());
    drop(host);
    let recovered = open_host(&fixture.path, executor.clone()).unwrap();
    recovered.poll_once().unwrap();
    assert_eq!(executor.dispatches.load(Ordering::SeqCst), 1);
    executor.lose_ack.store(false, Ordering::SeqCst);
    executor.complete("a");
    recovered.poll_once().unwrap();
    assert_eq!(executor.dispatches.load(Ordering::SeqCst), 2);
    assert_eq!(
        recovered.inspect(&run.run_id).unwrap().nodes[0].status,
        NodeStatus::Complete
    );
}

#[test]
fn pause_intent_survives_restart_and_blocks_new_admission() {
    let fixture = Fixture::new();
    let executor = Executor::new();
    let host = open_host(&fixture.path, executor.clone()).unwrap();
    let run = start(&host, graph());
    host.control(&run.run_id, ControlCommand::Pause).unwrap();
    drop(host);
    let host = open_host(&fixture.path, executor.clone()).unwrap();
    host.poll_once().unwrap();
    assert_eq!(host.inspect(&run.run_id).unwrap().status, RunStatus::Paused);
    assert_eq!(executor.prepares.load(Ordering::SeqCst), 0);
    host.control(&run.run_id, ControlCommand::Resume).unwrap();
    host.poll_once().unwrap();
    assert_eq!(executor.dispatches.load(Ordering::SeqCst), 2);
}

#[test]
fn effective_model_change_blocks_the_original_run_and_requires_a_fork() {
    let fixture = Fixture::new();
    let executor = Executor::new();
    let host = open_host(&fixture.path, executor.clone()).unwrap();
    let run = start(&host, graph());
    *executor.model.lock().unwrap() = "lab/new-model".into();
    host.poll_once().unwrap();
    assert_eq!(executor.prepares.load(Ordering::SeqCst), 0);
    let old = host.inspect(&run.run_id).unwrap();
    assert_eq!(old.status, RunStatus::Failed);
    assert_eq!(old.nodes[0].binding.as_ref().unwrap().model_id, "lab/model");
    let fork = host
        .fork_run(&run.run_id, &run.revision_id, "fork-request", true)
        .unwrap();
    assert_eq!(fork.parent_run_id.as_deref(), Some(run.run_id.as_str()));
    assert_eq!(
        fork.nodes[0].binding.as_ref().unwrap().model_id,
        "lab/new-model"
    );
    host.poll_once().unwrap();
    assert_eq!(executor.dispatches.load(Ordering::SeqCst), 2);
    assert_eq!(
        host.fork_run(&run.run_id, &run.revision_id, "fork-request", true)
            .unwrap()
            .run_id,
        fork.run_id
    );
}

#[test]
fn modified_dependency_artifact_never_releases_the_join() {
    let fixture = Fixture::new();
    let executor = Executor::new();
    let host = open_host(&fixture.path, executor.clone()).unwrap();
    let run = start(&host, graph());
    host.poll_once().unwrap();
    executor.complete("a");
    host.poll_once().unwrap();
    std::fs::write(
        fixture.path.join("results/a.txt"),
        "Replaced after validation",
    )
    .unwrap();
    executor.complete("b");
    host.poll_once().unwrap();
    let result = host.inspect(&run.run_id).unwrap();
    assert_eq!(result.nodes[2].status, NodeStatus::Blocked);
    assert!(result.nodes[2]
        .error
        .as_ref()
        .unwrap()
        .contains("artifact changed"));
}

#[test]
fn join_preserves_evidence_only_artifacts_and_original_input_receipts() {
    for changed in ["results/a.txt", "source.txt"] {
        let fixture = Fixture::new();
        std::fs::write(fixture.path.join("source.txt"), "Original measured input").unwrap();
        let executor = Executor::new();
        let host = open_host(&fixture.path, executor.clone()).unwrap();
        let mut definition = graph();
        let mut final_node = definition.nodes[1].clone();
        if let WorkflowNode::Agent {
            inputs,
            output_contract,
            ..
        } = &mut definition.nodes[0]
        {
            inputs.push(ArtifactInput {
                path: "source.txt".into(),
                description: "Original observation".into(),
            });
            output_contract.artifacts.clear();
        }
        if let WorkflowNode::Template { depends_on, .. } = &mut definition.nodes[2] {
            *depends_on = vec!["a".into()];
        }
        if let WorkflowNode::Agent {
            id,
            depends_on,
            output_contract,
            ..
        } = &mut final_node
        {
            *id = "final".into();
            *depends_on = vec!["join".into(), "b".into()];
            output_contract.artifacts = vec!["results/final.txt".into()];
        }
        definition.nodes.push(final_node);
        let run = start(&host, definition);
        host.poll_once().unwrap();
        executor.complete("a");
        if let Some(Observation::Completed(handoff)) =
            executor.observations.lock().unwrap().get_mut("a")
        {
            handoff.artifacts.clear(); // a.txt appears only as artifact evidence.
        }
        host.poll_once().unwrap();
        let joined = host.inspect(&run.run_id).unwrap();
        assert_eq!(joined.nodes[2].status, NodeStatus::Complete);
        for path in ["results/a.txt", "source.txt"] {
            assert!(joined.nodes[2].attempts[0]
                .artifacts
                .iter()
                .any(|r| r.path == path));
            assert!(joined.nodes[2].attempts[0]
                .input_receipts
                .iter()
                .any(|r| r.path == path));
        }
        std::fs::write(fixture.path.join(changed), "Changed after the join").unwrap();
        executor.complete("b");
        host.poll_once().unwrap();
        let blocked = host.inspect(&run.run_id).unwrap();
        assert_eq!(blocked.nodes[3].status, NodeStatus::Blocked, "{changed}");
        assert!(blocked.nodes[3]
            .error
            .as_ref()
            .unwrap()
            .contains("artifact changed"));
        assert_eq!(executor.dispatches.load(Ordering::SeqCst), 2);
    }
}

#[test]
fn cancellation_after_session_receipt_prevents_the_pending_prompt() {
    let fixture = Fixture::new();
    let executor = Executor::new();
    let host = open_host(&fixture.path, executor.clone()).unwrap();
    let run = start(&host, graph());
    // Reproduce the persisted boundary between session preparation and prompt
    // acceptance without a timing-dependent thread race.
    let mut request = host.claim(&run.run_id, "a", Vec::new()).unwrap().unwrap();
    let session = executor.prepare(&request).unwrap();
    request.session_id = Some(session.clone());
    assert!(host.record_prepared(&request, &session).unwrap());
    host.control(&run.run_id, ControlCommand::Cancel).unwrap();
    host.dispatch_prepared(&request).unwrap();
    assert_eq!(executor.dispatches.load(Ordering::SeqCst), 0);
    let cancelled = host.inspect(&run.run_id).unwrap();
    assert_eq!(cancelled.status, RunStatus::Cancelled);
    assert_eq!(cancelled.nodes[0].attempts[0].session_id, Some(session));
    assert_eq!(cancelled.nodes[0].status, NodeStatus::Cancelled);
}

#[test]
fn cancellation_during_dispatch_waits_for_acceptance_then_interrupts() {
    let fixture = Fixture::new();
    let executor = Executor::new();
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    *executor.dispatch_pause.lock().unwrap() = Some((entered_tx, release_rx));
    let host = open_host(&fixture.path, executor.clone()).unwrap();
    let mut definition = graph();
    definition.nodes.truncate(1);
    let run = start(&host, definition);
    let polling = host.clone();
    let worker = std::thread::spawn(move || polling.poll_once().unwrap());
    entered_rx
        .recv_timeout(std::time::Duration::from_secs(3))
        .unwrap();
    let cancelling = host.clone();
    let run_id = run.run_id.clone();
    let (cancelled_tx, cancelled_rx) = std::sync::mpsc::channel();
    let cancel = std::thread::spawn(move || {
        cancelled_tx
            .send(cancelling.control(&run_id, ControlCommand::Cancel))
            .unwrap()
    });
    // Network dispatch does not hold SQLite's lock; readers remain responsive.
    assert_eq!(
        host.inspect(&run.run_id).unwrap().nodes[0].status,
        NodeStatus::Dispatching
    );
    assert!(matches!(
        cancelled_rx.recv_timeout(std::time::Duration::from_millis(30)),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout)
    ));
    release_tx.send(()).unwrap();
    cancelled_rx
        .recv_timeout(std::time::Duration::from_secs(3))
        .unwrap()
        .unwrap();
    worker.join().unwrap();
    cancel.join().unwrap();
    host.poll_once().unwrap();
    assert_eq!(executor.dispatches.load(Ordering::SeqCst), 1);
    assert!(executor.cancellations.load(Ordering::SeqCst) >= 1);
    assert_eq!(
        host.inspect(&run.run_id).unwrap().status,
        RunStatus::Cancelled
    );
}

#[test]
fn assignment_budget_is_shared_and_not_reset_by_fork() {
    let fixture = Fixture::new();
    let executor = Executor::new();
    let host = open_host(&fixture.path, executor.clone()).unwrap();
    let mut definition = graph();
    definition.limits.max_assignments = 1;
    let run = start(&host, definition);
    host.poll_once().unwrap();
    assert_eq!(executor.dispatches.load(Ordering::SeqCst), 1);
    executor.complete("a");
    host.poll_once().unwrap();
    let fork = host
        .fork_run(&run.run_id, &run.revision_id, "budget-fork", true)
        .unwrap();
    assert_eq!(fork.assignments_started, 1);
    host.poll_once().unwrap();
    assert_eq!(executor.dispatches.load(Ordering::SeqCst), 1);
    assert_eq!(
        host.inspect(&fork.run_id).unwrap().status,
        RunStatus::Failed
    );
}

#[test]
fn pending_approval_identity_and_pause_survive_reconciliation() {
    let fixture = Fixture::new();
    let executor = Executor::new();
    let host = open_host(&fixture.path, executor.clone()).unwrap();
    let run = start(&host, graph());
    host.poll_once().unwrap();
    let approval = PendingApproval {
        request_id: "permission-1".into(),
        action: "shell".into(),
        resources: vec!["calculate".into()],
        kind: ApprovalKind::Permission,
        prompt: None,
        form_fields: Vec::new(),
    };
    executor
        .observations
        .lock()
        .unwrap()
        .insert("a".into(), Observation::AwaitingApproval(approval.clone()));
    host.poll_once().unwrap();
    host.control(&run.run_id, ControlCommand::Pause).unwrap();
    drop(host);
    let host = open_host(&fixture.path, executor.clone()).unwrap();
    assert_eq!(
        host.inspect(&run.run_id).unwrap().control,
        RunControl::Paused
    );
    host.poll_once().unwrap();
    assert_eq!(
        host.inspect(&run.run_id).unwrap().nodes[0].attempts[0].pending_approval,
        Some(approval)
    );
    let changed = PendingApproval {
        request_id: "permission-2".into(),
        action: "shell".into(),
        resources: vec!["changed command".into()],
        kind: ApprovalKind::Permission,
        prompt: None,
        form_fields: Vec::new(),
    };
    executor
        .observations
        .lock()
        .unwrap()
        .insert("a".into(), Observation::AwaitingApproval(changed.clone()));
    host.poll_once().unwrap();
    assert_eq!(
        host.inspect(&run.run_id).unwrap().nodes[0].attempts[0].pending_approval,
        Some(changed)
    );
    assert_eq!(executor.dispatches.load(Ordering::SeqCst), 2);
}

#[test]
fn drafts_are_optimistic_and_published_revisions_are_immutable() {
    let fixture = Fixture::new();
    let executor = Executor::new();
    let host = open_host(&fixture.path, executor).unwrap();
    let draft = host.create_draft(graph()).unwrap();
    let revision = host.publish(&draft.id, 1).unwrap();
    let mut edited = graph();
    edited.title = "Edited".into();
    host.revise_draft(&draft.id, 1, edited).unwrap();
    assert!(host.revise_draft(&draft.id, 1, graph()).is_err());
    assert!(host.publish(&draft.id, 1).is_err());
    assert_eq!(
        host.get_revision(&revision.id).unwrap().definition.title,
        "Two branches"
    );
    let first = host.start(&revision.id, "same-request").unwrap();
    assert_eq!(
        host.start(&revision.id, "same-request").unwrap().run_id,
        first.run_id
    );
}

#[test]
fn validation_rejects_cycles_unknown_conditions_reviewer_and_traversal() {
    let mut definition = graph();
    if let WorkflowNode::Agent { depends_on, .. } = &mut definition.nodes[0] {
        *depends_on = vec!["join".into()];
    }
    assert!(validation::definition(&definition)
        .unwrap_err()
        .contains("cycle"));
    let unsupported = serde_json::json!({"schemaVersion":1,"title":"Condition","goal":"Test","nodes":[{"kind":"condition","id":"condition","condition":true}]});
    assert!(serde_json::from_value::<Definition>(unsupported).is_err());
    let mut definition = graph();
    if let WorkflowNode::Agent { expert_id, .. } = &mut definition.nodes[0] {
        *expert_id = "reviewer".into();
    }
    assert!(validation::definition(&definition).is_err());
    for path in [
        "../secret",
        "/etc/passwd",
        "C:/secret",
        "data/../secret",
        "\\\\host\\secret",
    ] {
        assert!(validation::relative_path(path).is_err());
    }
    assert!(validation::relative_path("data/100%-yield and Unicode-材料.csv").is_ok());
}

#[test]
fn the_store_has_one_writer_and_unknown_versions_are_not_discarded() {
    let fixture = Fixture::new();
    let executor = Executor::new();
    let host = open_host(&fixture.path, executor.clone()).unwrap();
    assert!(open_host(&fixture.path, executor.clone()).is_err());
    drop(host);
    let connection =
        rusqlite::Connection::open(fixture.path.join(".openscience/workflows.db")).unwrap();
    connection
        .execute(
            "UPDATE workflow_meta SET value=99 WHERE key='schema_version'",
            [],
        )
        .unwrap();
    drop(connection);
    assert!(open_host(&fixture.path, executor).is_err());
}

#[cfg(any(unix, windows))]
fn file_link(target: &Path, path: &Path) -> bool {
    #[cfg(unix)]
    let result = std::os::unix::fs::symlink(target, path);
    #[cfg(windows)]
    let result = std::os::windows::fs::symlink_file(target, path);
    match result {
        Ok(()) => true,
        #[cfg(windows)]
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            eprintln!(
                "Skipping symlink fixture: Windows requires Developer Mode or symlink privilege"
            );
            false
        }
        Err(error) => panic!("Cannot create symlink fixture: {error}"),
    }
}

#[cfg(any(unix, windows))]
fn directory_link(target: &Path, path: &Path) -> bool {
    #[cfg(unix)]
    let result = std::os::unix::fs::symlink(target, path);
    #[cfg(windows)]
    let result = std::os::windows::fs::symlink_dir(target, path);
    match result {
        Ok(()) => true,
        #[cfg(windows)]
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            eprintln!("Skipping directory symlink fixture: Windows requires Developer Mode or symlink privilege");
            false
        }
        Err(error) => panic!("Cannot create directory symlink fixture: {error}"),
    }
}

#[cfg(any(unix, windows))]
#[test]
fn dangling_state_file_and_sqlite_sidecar_links_never_create_external_files() {
    for name in [
        "workflows.lock",
        "workflows.db",
        "workflows.db-wal",
        "workflows.db-shm",
        "workflows.db-journal",
    ] {
        let fixture = Fixture::new();
        let outside = Fixture::new();
        let state = fixture.path.join(".openscience");
        std::fs::create_dir(&state).unwrap();
        let external = outside.path.join("must-not-create");
        if !file_link(&external, &state.join(name)) {
            return;
        }
        assert!(open_host(&fixture.path, Executor::new()).is_err(), "{name}");
        assert!(!external.exists(), "{name} created an external file");
    }
}

#[cfg(any(unix, windows))]
#[test]
fn state_and_backup_directory_links_are_rejected_even_when_targets_are_missing() {
    for target_exists in [false, true] {
        let fixture = Fixture::new();
        let outside = Fixture::new();
        let target = outside.path.join("external-state");
        if target_exists {
            std::fs::create_dir(&target).unwrap();
        }
        if !directory_link(&target, &fixture.path.join(".openscience")) {
            return;
        }
        assert!(open_host(&fixture.path, Executor::new()).is_err());
        assert!(!target.join("workflows.db").exists());
        assert!(!target.join("workflows.lock").exists());
    }
    for target_exists in [false, true] {
        let fixture = Fixture::new();
        let outside = Fixture::new();
        let host = open_host(&fixture.path, Executor::new()).unwrap();
        let target = outside.path.join("external-backup");
        if target_exists {
            std::fs::create_dir(&target).unwrap();
        }
        if !directory_link(
            &target,
            &fixture.path.join(".openscience/workflow-snapshots"),
        ) {
            return;
        }
        assert!(host.backup_store().is_err());
        if target_exists {
            assert_eq!(std::fs::read_dir(&target).unwrap().count(), 0);
        } else {
            assert!(!target.exists());
        }
    }
}

#[test]
fn the_host_worker_completes_without_frontend_event_collection() {
    let fixture = Fixture::new();
    let executor = Executor::new();
    executor.auto_complete.store(true, Ordering::SeqCst);
    let host = open_host(&fixture.path, executor).unwrap();
    let run = start(&host, graph());
    host.start_worker().unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(4);
    while host.inspect(&run.run_id).unwrap().status != RunStatus::Complete
        && std::time::Instant::now() < deadline
    {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(
        host.inspect(&run.run_id).unwrap().status,
        RunStatus::Complete
    );
    host.stop_worker();
    while host.is_worker_running() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

#[test]
fn shutdown_fences_late_receipts_and_preserves_native_session_ownership() {
    let fixture = Fixture::new();
    let executor = Executor::new();
    let host = open_host(&fixture.path, executor.clone()).unwrap();
    let run = start(&host, graph());
    host.poll_once().unwrap();
    let old_request = executor.request("a");
    host.shutdown().unwrap();
    host.observe(&old_request, Observation::Failed("Late callback".into()))
        .unwrap();
    let recovered = host.inspect(&run.run_id).unwrap();
    assert_eq!(recovered.nodes[0].status, NodeStatus::RecoveryRequired);
    assert_eq!(
        recovered.nodes[0].attempts[0].generation,
        old_request.generation + 1
    );
    assert_eq!(
        recovered.nodes[0].attempts[0].session_id,
        old_request.session_id
    );
    assert!(host.has_active_runs().unwrap());
}

#[test]
fn export_and_sqlite_backup_preserve_a_consistent_recovery_watermark() {
    let fixture = Fixture::new();
    let executor = Executor::new();
    let host = open_host(&fixture.path, executor).unwrap();
    let run = start(&host, graph());
    host.control(&run.run_id, ControlCommand::Pause).unwrap();
    let exported = host.export_run(&run.run_id).unwrap();
    assert_eq!(exported.snapshot.control, RunControl::Paused);
    assert_eq!(
        exported.events.last().unwrap().sequence,
        exported.snapshot.sequence
    );
    let manifest = host.backup_store().unwrap();
    assert_eq!(
        manifest.run_watermarks[0].sequence,
        exported.snapshot.sequence
    );
    let db = rusqlite::Connection::open(fixture.path.join(&manifest.database.path)).unwrap();
    let json: String = db
        .query_row(
            "SELECT json FROM workflow_runs WHERE id=?1",
            [&run.run_id],
            |r| r.get(0),
        )
        .unwrap();
    let backed_up: Snapshot = serde_json::from_str(&json).unwrap();
    assert_eq!(backed_up.sequence, exported.snapshot.sequence);
    assert_eq!(backed_up.status, RunStatus::Paused);
    assert_eq!(
        validation::artifact(host.workspace(), &manifest.database.path).unwrap(),
        manifest.database
    );
}

#[test]
fn cancellation_stops_future_dispatch_and_never_relabels_completed_work() {
    let fixture = Fixture::new();
    let executor = Executor::new();
    let host = open_host(&fixture.path, executor.clone()).unwrap();
    let run = start(&host, graph());
    host.poll_once().unwrap();
    host.control(&run.run_id, ControlCommand::Cancel).unwrap();
    host.poll_once().unwrap();
    assert_eq!(
        host.inspect(&run.run_id).unwrap().status,
        RunStatus::Cancelled
    );
    assert_eq!(executor.dispatches.load(Ordering::SeqCst), 2);
    assert!(executor.cancellations.load(Ordering::SeqCst) >= 2);
    let complete = start(&host, graph());
    host.poll_once().unwrap();
    executor.complete("a");
    executor.complete("b");
    host.poll_once().unwrap();
    assert_eq!(
        host.inspect(&complete.run_id).unwrap().status,
        RunStatus::Complete
    );
    assert_eq!(
        host.control(&complete.run_id, ControlCommand::Cancel)
            .unwrap()
            .status,
        RunStatus::Complete
    );
}

#[test]
fn explicit_interruption_acknowledgement_preserves_receipts_and_never_replays() {
    let fixture = Fixture::new();
    let executor = Executor::new();
    executor.lose_ack.store(true, Ordering::SeqCst);
    let host = open_host(&fixture.path, executor.clone()).unwrap();
    let run = start(&host, graph());
    host.poll_once().unwrap();
    let before = host.inspect(&run.run_id).unwrap();
    let original = before.nodes[0].attempts[0].clone();
    let acknowledged = host
        .control(
            &run.run_id,
            ControlCommand::AcknowledgeInterruption {
                node_id: "a".into(),
            },
        )
        .unwrap();
    assert_eq!(acknowledged.control, RunControl::Paused);
    assert_eq!(acknowledged.status, RunStatus::Paused);
    assert_eq!(acknowledged.nodes[0].status, NodeStatus::Interrupted);
    assert_eq!(
        acknowledged.nodes[0].attempts[0].session_id,
        original.session_id
    );
    assert_eq!(acknowledged.nodes[0].attempts[0].id, original.id);
    assert!(acknowledged.nodes[0]
        .error
        .as_ref()
        .unwrap()
        .contains("does not prove"));
    host.poll_once().unwrap();
    assert_eq!(executor.dispatches.load(Ordering::SeqCst), 1);
    assert!(!host.has_active_runs().unwrap());
    assert!(host
        .control(
            &run.run_id,
            ControlCommand::AcknowledgeInterruption {
                node_id: "b".into()
            }
        )
        .is_err());
    host.control(
        &run.run_id,
        ControlCommand::Retry {
            node_id: "a".into(),
        },
    )
    .unwrap();
    host.poll_once().unwrap();
    assert_eq!(executor.dispatches.load(Ordering::SeqCst), 1);
    let encoded = serde_json::to_value(ControlCommand::AcknowledgeInterruption {
        node_id: "a".into(),
    })
    .unwrap();
    assert_eq!(
        encoded,
        serde_json::json!({"kind":"acknowledgeInterruption","nodeId":"a"})
    );
}

#[test]
fn system_default_engine_defaults_to_langgraph_and_persists_switches() {
    let fixture = Fixture::new();
    let root = fixture.path.canonicalize().unwrap();
    let env = crate::Env::new(
        root.join("private"),
        root.join("resources"),
        None,
        "test".into(),
    );
    assert_eq!(engine::default_engine(&env), EngineKind::LangGraph);
    let initial = crate::workflow_runtime::api(&env, None, "engineStatus", serde_json::Value::Null)
        .unwrap();
    assert_eq!(initial["defaultEngine"], "langgraph");
    assert_eq!(initial["engine"], "langgraph");
    assert_eq!(initial["engines"]["langgraph"]["engine"], "langgraph");
    assert_eq!(initial["engines"]["evoflow"]["engine"], "evoflow");

    let switched = crate::workflow_runtime::api(
        &env,
        None,
        "setDefaultEngine",
        serde_json::json!({ "engine": "evoflow" }),
    )
    .unwrap();
    assert_eq!(switched["defaultEngine"], "evoflow");
    assert_eq!(switched["engine"], "evoflow");
    assert_eq!(engine::default_engine(&env), EngineKind::EvoFlow);

    let back = crate::workflow_runtime::api(
        &env,
        None,
        "setDefaultEngine",
        serde_json::json!({ "engine": "langgraph" }),
    )
    .unwrap();
    assert_eq!(back["defaultEngine"], "langgraph");
    assert_eq!(engine::default_engine(&env), EngineKind::LangGraph);
}

#[test]
fn rich_v2_branching_templates_human_gate_tool_and_loop_execute_end_to_end() {
    let fixture = Fixture::new();
    std::fs::write(fixture.path.join("results/sample.txt"), "hello-v2").unwrap();
    let host = open_host(&fixture.path, Executor::new()).unwrap();

    let def: Definition = serde_json::from_value(serde_json::json!({
        "schemaVersion": 2,
        "title": "Hybrid v2 test",
        "goal": "Exercise deterministic nodes, branching, human gate, and loop",
        "inputsSchema": [
            { "key": "mode", "label": "Mode", "fieldType": "string", "required": true }
        ],
        "defaultInputs": { "mode": "fast" },
        "nodes": [
            {
                "kind": "tool",
                "id": "read_tool",
                "dependsOn": [],
                "serverId": "matscope",
                "toolName": "read_text_file",
                "arguments": { "path": "results/sample.txt" }
            },
            {
                "kind": "if_else",
                "id": "route",
                "dependsOn": ["read_tool"],
                "branches": [
                    { "id": "fast_path", "label": "Fast", "condition": "inputs.mode == 'fast' && nodes.read_tool.outputs.content == 'hello-v2'" }
                ],
                "defaultBranchId": "slow_path"
            },
            {
                "kind": "template",
                "id": "fast_fmt",
                "dependsOn": ["route"],
                "when": { "sourceNode": "route", "branchId": "fast_path" },
                "template": "jinja",
                "source": "FAST: {{#nodes.read_tool.outputs.content#}}"
            },
            {
                "kind": "template",
                "id": "slow_fmt",
                "dependsOn": ["route"],
                "when": { "sourceNode": "route", "branchId": "slow_path" },
                "template": "jinja",
                "source": "SLOW"
            },
            {
                "kind": "template",
                "id": "merge",
                "dependsOn": ["fast_fmt", "slow_fmt"],
                "template": "join",
                "joinMode": "any_settled"
            },
            {
                "kind": "human_gate",
                "id": "gate",
                "dependsOn": ["merge"],
                "prompt": "Confirm {{#nodes.fast_fmt.outputs.text#}}",
                "reviewArtifacts": ["results/sample.txt"],
                "formFields": [
                    { "key": "reviewer", "label": "Reviewer", "fieldType": "string", "required": true }
                ]
            },
            {
                "kind": "loop",
                "id": "iter",
                "dependsOn": ["gate"],
                "mode": "for_each",
                "itemsExpr": "nodes.gate.outputs.items",
                "maxIterations": 5,
                "bodyNodes": [
                    {
                        "kind": "template",
                        "id": "item_tpl",
                        "dependsOn": [],
                        "template": "jinja",
                        "source": "Item={{#loop.item#}}"
                    }
                ]
            }
        ],
        "limits": { "maxParallelNodes": 2, "maxNodes": 12, "maxAttempts": 2, "maxAssignments": 24 }
    }))
    .unwrap();

    let run = host.start_temporary(def, "v2-req-1").unwrap();
    host.poll_once().unwrap();
    let snap = host.inspect(&run.run_id).unwrap();
    assert_eq!(snap.nodes[0].status, NodeStatus::AwaitingApproval);
    let req_id = snap.nodes[0].attempts[0]
        .pending_approval
        .as_ref()
        .unwrap()
        .request_id
        .clone();

    host.control(
        &run.run_id,
        ControlCommand::ReplyApproval {
            node_id: "read_tool".into(),
            request_id: req_id,
            approved: true,
            payload: None,
            lease_scope: None,
        },
    )
    .unwrap();
    host.poll_once().unwrap();

    let snap = host.inspect(&run.run_id).unwrap();
    assert_eq!(snap.nodes[0].status, NodeStatus::Complete);
    assert_eq!(snap.nodes[1].status, NodeStatus::Complete);
    assert_eq!(snap.nodes[2].status, NodeStatus::Complete);
    assert_eq!(snap.nodes[3].status, NodeStatus::Skipped);
    assert_eq!(snap.nodes[4].status, NodeStatus::Complete);
    assert_eq!(snap.nodes[5].status, NodeStatus::AwaitingApproval);

    let gate_req_id = snap.nodes[5].attempts[0]
        .pending_approval
        .as_ref()
        .unwrap()
        .request_id
        .clone();
    // Missing required field should fail cleanly
    assert!(host
        .control(
            &run.run_id,
            ControlCommand::ReplyApproval {
                node_id: "gate".into(),
                request_id: gate_req_id.clone(),
                approved: true,
                payload: Some(serde_json::json!({})),
                lease_scope: None,
            }
        )
        .is_err());

    host.control(
        &run.run_id,
        ControlCommand::ReplyApproval {
            node_id: "gate".into(),
            request_id: gate_req_id,
            approved: true,
            payload: Some(serde_json::json!({ "reviewer": "alice", "items": ["x", "y"] })),
            lease_scope: None,
        },
    )
    .unwrap();
    host.poll_once().unwrap();

    let final_snap = host.inspect(&run.run_id).unwrap();
    assert_eq!(final_snap.status, RunStatus::Complete);
    assert_eq!(final_snap.nodes[6].status, NodeStatus::Complete);
    assert_eq!(
        final_snap.nodes[6].attempts[0].outputs.as_ref().unwrap()["iterations"],
        serde_json::json!(2)
    );
}

#[test]
fn run_lease_on_error_continue_test_node_and_llm_in_loop_work() {
    let fixture = Fixture::new();
    std::fs::write(fixture.path.join("results/doc.txt"), "hello").unwrap();
    let executor = Executor::new();
    executor.auto_complete.store(true, Ordering::SeqCst);
    let host = open_host(&fixture.path, executor).unwrap();

    // 1. Test `test_node` gating on side-effecting tool and succeeding once approved
    let def: Definition = serde_json::from_value(serde_json::json!({
        "schemaVersion": 2,
        "title": "Lease & error recovery & loop LLM",
        "goal": "Verify leases, onError=continue, test_node, and LLM inside loop",
        "defaultInputs": { "items": ["a", "b"] },
        "nodes": [
            {
                "kind": "tool",
                "id": "read_first",
                "dependsOn": [],
                "serverId": "matscope",
                "toolName": "read_text_file",
                "arguments": { "path": "results/doc.txt" }
            },
            {
                "kind": "tool",
                "id": "read_second",
                "dependsOn": ["read_first"],
                "serverId": "matscope",
                "toolName": "read_text_file",
                "arguments": { "path": "results/missing.txt" },
                "onError": "continue"
            },
            {
                "kind": "loop",
                "id": "batch_llm",
                "dependsOn": ["read_second"],
                "mode": "for_each",
                "itemsExpr": "inputs.items",
                "maxIterations": 5,
                "bodyNodes": [
                    {
                        "kind": "template",
                        "id": "prep",
                        "dependsOn": [],
                        "template": "jinja",
                        "source": "Item={{#loop.item#}}"
                    },
                    {
                        "kind": "llm",
                        "id": "loop_llm",
                        "dependsOn": ["prep"],
                        "model": { "kind": "inherit-expert" },
                        "userPrompt": "Summarize {{#nodes.prep.outputs.text#}}"
                    }
                ]
            }
        ],
        "limits": { "maxParallelNodes": 2, "maxNodes": 12, "maxAttempts": 2, "maxAssignments": 24 }
    }))
    .unwrap();

    let needs = host.test_node(&def, "read_first", None, None, false).unwrap();
    assert_eq!(needs["status"], serde_json::json!("needs_approval"));
    let ok_step = host.test_node(&def, "read_first", None, None, true).unwrap();
    assert_eq!(ok_step["status"], serde_json::json!("complete"));
    assert_eq!(ok_step["outputs"]["content"], serde_json::json!("hello"));

    // 2. Run workflow with `leaseScope: "run"` so read_second executes automatically without second approval,
    // and recovers its missing-file error via `onError: "continue"`.
    let run = host.start_temporary(def, "lease-req-1").unwrap();
    host.poll_once().unwrap();
    let snap = host.inspect(&run.run_id).unwrap();
    let req_id = snap.nodes[0].attempts[0].pending_approval.as_ref().unwrap().request_id.clone();

    host.control(
        &run.run_id,
        ControlCommand::ReplyApproval {
            node_id: "read_first".into(),
            request_id: req_id,
            approved: true,
            payload: None,
            lease_scope: Some("run".into()),
        },
    )
    .unwrap();
    for _ in 0..3 {
        host.poll_once().unwrap();
    }
    let final_snap = host.inspect(&run.run_id).unwrap();
    assert_eq!(final_snap.status, RunStatus::Complete);
    assert_eq!(final_snap.approved_leases, vec!["workflow.tool.matscope/read_text_file".to_string()]);
    assert_eq!(final_snap.nodes[1].status, NodeStatus::Complete);
    assert_eq!(final_snap.nodes[1].attempts[0].outputs.as_ref().unwrap()["ok"], serde_json::json!(false));
    assert_eq!(final_snap.nodes[2].status, NodeStatus::Complete);
    assert_eq!(final_snap.nodes[2].attempts[0].outputs.as_ref().unwrap()["iterations"], serde_json::json!(2));
}
