use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

pub const SCHEMA_VERSION: u32 = 1;
pub const DEFINITION_SCHEMA_VERSION: u32 = 2;

pub fn supported_definition_schema(version: u32) -> bool {
    matches!(version, 1 | 2)
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Definition {
    pub schema_version: u32,
    pub title: String,
    pub goal: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inputs_schema: Vec<WorkflowInputField>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub default_inputs: Map<String, Value>,
    pub nodes: Vec<WorkflowNode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canvas: Option<WorkflowCanvas>,
    #[serde(default)]
    pub limits: WorkflowLimits,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkflowInputField {
    pub key: String,
    pub label: String,
    #[serde(default)]
    pub field_type: InputFieldType,
    #[serde(default)]
    pub required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_value: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum InputFieldType {
    #[default]
    String,
    Number,
    Boolean,
    Json,
    FilePath,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BranchCondition {
    pub source_node: String,
    pub branch_id: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IfElseBranch {
    pub id: String,
    pub label: String,
    pub condition: String,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum JoinMode {
    #[default]
    All,
    AnySettled,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum CodeLanguage {
    Python,
    R,
    Shell,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "UPPERCASE")]
pub enum HttpMethod {
    #[default]
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LoopMode {
    #[default]
    ForEach,
    While,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ErrorBehavior {
    #[default]
    Fail,
    Continue,
}

fn is_fail_behavior(behavior: &ErrorBehavior) -> bool {
    *behavior == ErrorBehavior::Fail
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RetryPolicy {
    #[serde(default)]
    pub max_retries: u32,
    #[serde(default = "default_backoff_ms")]
    pub backoff_ms: u64,
}

fn default_backoff_ms() -> u64 {
    1000
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkflowCanvas {
    pub positions: BTreeMap<String, NodePosition>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct NodePosition {
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkflowLimits {
    pub max_parallel_nodes: u32,
    pub max_nodes: u32,
    pub max_attempts: u32,
    pub max_assignments: u32,
}

impl Default for WorkflowLimits {
    fn default() -> Self {
        Self {
            max_parallel_nodes: 2,
            max_nodes: 12,
            max_attempts: 2,
            max_assignments: 24,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum WorkflowNode {
    Agent {
        id: String,
        expert_id: String,
        goal: String,
        #[serde(default)]
        model: ModelPolicy,
        #[serde(default)]
        depends_on: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        when: Option<BranchCondition>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        skills: Vec<String>,
        #[serde(default)]
        inputs: Vec<ArtifactInput>,
        #[serde(default)]
        viewpoint: Option<String>,
        #[serde(default)]
        output_contract: OutputContract,
        #[serde(default, skip_serializing_if = "is_fail_behavior")]
        on_error: ErrorBehavior,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        retry_policy: Option<RetryPolicy>,
    },
    Llm {
        id: String,
        #[serde(default)]
        depends_on: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        when: Option<BranchCondition>,
        #[serde(default)]
        model: ModelPolicy,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        system_prompt: Option<String>,
        user_prompt: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        temperature: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        response_schema: Option<Value>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        inputs: Vec<ArtifactInput>,
        #[serde(default)]
        output_contract: OutputContract,
        #[serde(default, skip_serializing_if = "is_fail_behavior")]
        on_error: ErrorBehavior,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        retry_policy: Option<RetryPolicy>,
    },
    Code {
        id: String,
        #[serde(default)]
        depends_on: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        when: Option<BranchCondition>,
        language: CodeLanguage,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        script: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        script_path: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        args: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        inputs: Vec<ArtifactInput>,
        #[serde(default)]
        output_contract: OutputContract,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_sec: Option<u64>,
        #[serde(default, skip_serializing_if = "is_fail_behavior")]
        on_error: ErrorBehavior,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        retry_policy: Option<RetryPolicy>,
    },
    Tool {
        id: String,
        #[serde(default)]
        depends_on: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        when: Option<BranchCondition>,
        server_id: String,
        tool_name: String,
        #[serde(default)]
        arguments: Value,
        #[serde(default)]
        output_contract: OutputContract,
        #[serde(default, skip_serializing_if = "is_fail_behavior")]
        on_error: ErrorBehavior,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        retry_policy: Option<RetryPolicy>,
    },
    Http {
        id: String,
        #[serde(default)]
        depends_on: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        when: Option<BranchCondition>,
        #[serde(default)]
        method: HttpMethod,
        url: String,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        headers: BTreeMap<String, String>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        query: BTreeMap<String, String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        extract_json_path: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_sec: Option<u64>,
        #[serde(default)]
        output_contract: OutputContract,
        #[serde(default, skip_serializing_if = "is_fail_behavior")]
        on_error: ErrorBehavior,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        retry_policy: Option<RetryPolicy>,
    },
    Template {
        id: String,
        #[serde(default)]
        depends_on: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        when: Option<BranchCondition>,
        template: TemplateKind,
        #[serde(default)]
        join_mode: JoinMode,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<String>,
        #[serde(default, skip_serializing_if = "is_fail_behavior")]
        on_error: ErrorBehavior,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        retry_policy: Option<RetryPolicy>,
    },
    IfElse {
        id: String,
        #[serde(default)]
        depends_on: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        when: Option<BranchCondition>,
        branches: Vec<IfElseBranch>,
        default_branch_id: String,
    },
    Loop {
        id: String,
        #[serde(default)]
        depends_on: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        when: Option<BranchCondition>,
        mode: LoopMode,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        items_expr: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        condition_expr: Option<String>,
        #[serde(default = "default_max_iterations")]
        max_iterations: u32,
        body_nodes: Vec<WorkflowNode>,
        #[serde(default)]
        output_contract: OutputContract,
        #[serde(default, skip_serializing_if = "is_fail_behavior")]
        on_error: ErrorBehavior,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        retry_policy: Option<RetryPolicy>,
    },
    HumanGate {
        id: String,
        #[serde(default)]
        depends_on: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        when: Option<BranchCondition>,
        prompt: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        review_artifacts: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        form_fields: Vec<WorkflowInputField>,
    },
    Subworkflow {
        id: String,
        #[serde(default)]
        depends_on: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        when: Option<BranchCondition>,
        workflow_id: String,
        #[serde(default = "default_scope")]
        scope: String,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        input_mapping: BTreeMap<String, String>,
        #[serde(default, skip_serializing_if = "is_fail_behavior")]
        on_error: ErrorBehavior,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        retry_policy: Option<RetryPolicy>,
    },
}

fn default_max_iterations() -> u32 {
    5
}

fn default_scope() -> String {
    "project".into()
}

impl WorkflowNode {
    pub fn id(&self) -> &str {
        match self {
            Self::Agent { id, .. }
            | Self::Llm { id, .. }
            | Self::Code { id, .. }
            | Self::Tool { id, .. }
            | Self::Http { id, .. }
            | Self::Template { id, .. }
            | Self::IfElse { id, .. }
            | Self::Loop { id, .. }
            | Self::HumanGate { id, .. }
            | Self::Subworkflow { id, .. } => id,
        }
    }

    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::Agent { .. } => "agent",
            Self::Llm { .. } => "llm",
            Self::Code { .. } => "code",
            Self::Tool { .. } => "tool",
            Self::Http { .. } => "http",
            Self::Template { .. } => "template",
            Self::IfElse { .. } => "if_else",
            Self::Loop { .. } => "loop",
            Self::HumanGate { .. } => "human_gate",
            Self::Subworkflow { .. } => "subworkflow",
        }
    }

    pub fn dependencies(&self) -> &[String] {
        match self {
            Self::Agent { depends_on, .. }
            | Self::Llm { depends_on, .. }
            | Self::Code { depends_on, .. }
            | Self::Tool { depends_on, .. }
            | Self::Http { depends_on, .. }
            | Self::Template { depends_on, .. }
            | Self::IfElse { depends_on, .. }
            | Self::Loop { depends_on, .. }
            | Self::HumanGate { depends_on, .. }
            | Self::Subworkflow { depends_on, .. } => depends_on,
        }
    }

    pub fn when(&self) -> Option<&BranchCondition> {
        match self {
            Self::Agent { when, .. }
            | Self::Llm { when, .. }
            | Self::Code { when, .. }
            | Self::Tool { when, .. }
            | Self::Http { when, .. }
            | Self::Template { when, .. }
            | Self::IfElse { when, .. }
            | Self::Loop { when, .. }
            | Self::HumanGate { when, .. }
            | Self::Subworkflow { when, .. } => when.as_ref(),
        }
    }

    pub fn inputs(&self) -> &[ArtifactInput] {
        match self {
            Self::Agent { inputs, .. } | Self::Llm { inputs, .. } | Self::Code { inputs, .. } => {
                inputs
            }
            _ => &[],
        }
    }

    pub fn output_contract(&self) -> Option<&OutputContract> {
        match self {
            Self::Agent {
                output_contract, ..
            }
            | Self::Llm {
                output_contract, ..
            }
            | Self::Code {
                output_contract, ..
            }
            | Self::Tool {
                output_contract, ..
            }
            | Self::Http {
                output_contract, ..
            }
            | Self::Loop {
                output_contract, ..
            } => Some(output_contract),
            _ => None,
        }
    }

    pub fn requires_model_binding(&self) -> bool {
        matches!(self, Self::Agent { .. } | Self::Llm { .. })
    }

    pub fn is_any_settled_join(&self) -> bool {
        matches!(
            self,
            Self::Template {
                template: TemplateKind::Join,
                join_mode: JoinMode::AnySettled,
                ..
            }
        )
    }

    pub fn on_error(&self) -> ErrorBehavior {
        match self {
            Self::Agent { on_error, .. }
            | Self::Llm { on_error, .. }
            | Self::Code { on_error, .. }
            | Self::Tool { on_error, .. }
            | Self::Http { on_error, .. }
            | Self::Template { on_error, .. }
            | Self::Loop { on_error, .. }
            | Self::Subworkflow { on_error, .. } => *on_error,
            Self::IfElse { .. } | Self::HumanGate { .. } => ErrorBehavior::Fail,
        }
    }

    pub fn retry_policy(&self) -> Option<&RetryPolicy> {
        match self {
            Self::Agent { retry_policy, .. }
            | Self::Llm { retry_policy, .. }
            | Self::Code { retry_policy, .. }
            | Self::Tool { retry_policy, .. }
            | Self::Http { retry_policy, .. }
            | Self::Template { retry_policy, .. }
            | Self::Loop { retry_policy, .. }
            | Self::Subworkflow { retry_policy, .. } => retry_policy.as_ref(),
            Self::IfElse { .. } | Self::HumanGate { .. } => None,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum ModelPolicy {
    #[default]
    InheritExpert,
    Pinned {
        model_id: String,
        #[serde(default)]
        variant: Option<String>,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum TemplateKind {
    Join,
    Jinja,
    JsonExtract,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArtifactInput {
    pub path: String,
    pub description: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OutputContract {
    #[serde(default)]
    pub artifacts: Vec<String>,
    #[serde(default)]
    pub require_evidence: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExecutionBinding {
    pub expert_id: String,
    pub model_id: String,
    pub variant: Option<String>,
    pub configuration_fingerprint: String,
    pub profile_revision: String,
    pub runtime_version: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Draft {
    pub id: String,
    pub revision: u64,
    pub definition: Definition,
    pub updated_at: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Revision {
    pub id: String,
    pub draft_id: String,
    pub draft_revision: u64,
    pub definition: Definition,
    pub published_at: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Running,
    Pausing,
    Paused,
    Cancelling,
    Cancelled,
    Complete,
    Failed,
    RecoveryRequired,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NodeStatus {
    Queued,
    Preparing,
    Dispatching,
    Running,
    AwaitingApproval,
    Cancelling,
    Complete,
    Skipped,
    Failed,
    Blocked,
    Interrupted,
    RecoveryRequired,
    Cancelled,
}

impl NodeStatus {
    pub fn active(&self) -> bool {
        matches!(
            self,
            Self::Preparing
                | Self::Dispatching
                | Self::Running
                | Self::AwaitingApproval
                | Self::Cancelling
        )
    }
    pub fn unsuccessful(&self) -> bool {
        matches!(
            self,
            Self::Failed
                | Self::Blocked
                | Self::Interrupted
                | Self::RecoveryRequired
                | Self::Cancelled
        )
    }
    pub fn settled_success(&self) -> bool {
        matches!(self, Self::Complete | Self::Skipped)
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalKind {
    #[default]
    Permission,
    HumanGate,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PendingApproval {
    pub request_id: String,
    pub action: String,
    pub resources: Vec<String>,
    #[serde(default)]
    pub kind: ApprovalKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub form_fields: Vec<WorkflowInputField>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArtifactReceipt {
    pub path: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum Evidence {
    Artifact { path: String, description: String },
    Source { url: String, description: String },
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Handoff {
    pub protocol: String,
    pub schema_version: u32,
    pub assignment_id: String,
    pub status: HandoffStatus,
    pub summary: String,
    pub evidence: Vec<Evidence>,
    pub artifacts: Vec<String>,
    pub limitations: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum HandoffStatus {
    Complete,
    Partial,
    Blocked,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Attempt {
    pub id: String,
    pub index: u32,
    pub generation: u64,
    pub status: NodeStatus,
    pub session_id: Option<String>,
    pub created_at: u64,
    pub updated_at: u64,
    pub input_receipts: Vec<ArtifactReceipt>,
    pub handoff: Option<Handoff>,
    pub artifacts: Vec<ArtifactReceipt>,
    pub pending_approval: Option<PendingApproval>,
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outputs: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_branch: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub host_approved: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeExecution {
    pub node: WorkflowNode,
    pub status: NodeStatus,
    pub binding: Option<ExecutionBinding>,
    pub attempts: Vec<Attempt>,
    pub error: Option<String>,
    pub reused_from: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub schema_version: u32,
    pub engine: String,
    #[serde(default)]
    pub source_revision: Option<String>,
    #[serde(default)]
    pub scheduler_error: Option<String>,
    pub run_id: String,
    pub revision_id: String,
    pub parent_run_id: Option<String>,
    pub title: String,
    pub goal: String,
    pub status: RunStatus,
    pub control: RunControl,
    pub limits: WorkflowLimits,
    pub assignments_started: u32,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub inputs: Map<String, Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub approved_leases: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thermal_completion: Option<ThermalCompletion>,
    pub nodes: Vec<NodeExecution>,
    pub sequence: u64,
    pub created_at: u64,
    pub updated_at: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThermalCompletion {
    pub session_id: String,
    pub primary_agent: String,
    #[serde(default)]
    pub delivered: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RunControl {
    Running,
    Paused,
    Cancelled,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    pub schema_version: u32,
    pub run_id: String,
    pub sequence: u64,
    pub timestamp: u64,
    pub kind: String,
    pub node_id: Option<String>,
    pub attempt_id: Option<String>,
    pub message: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunExport {
    pub schema_version: u32,
    pub engine: String,
    pub exported_at: u64,
    pub snapshot: Snapshot,
    pub revision: Revision,
    pub events: Vec<Event>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupManifest {
    pub schema_version: u32,
    pub engine: String,
    pub created_at: u64,
    pub database: ArtifactReceipt,
    pub run_watermarks: Vec<RunWatermark>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunWatermark {
    pub run_id: String,
    pub sequence: u64,
    pub status: RunStatus,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum ControlCommand {
    Pause,
    Resume,
    Cancel,
    Retry {
        node_id: String,
    },
    AcknowledgeInterruption {
        node_id: String,
    },
    ReplyApproval {
        node_id: String,
        request_id: String,
        approved: bool,
        #[serde(default)]
        payload: Option<Value>,
        #[serde(default)]
        lease_scope: Option<String>,
    },
}

#[derive(Clone, Debug)]
pub struct ExecutionRequest {
    pub workspace_path: std::path::PathBuf,
    pub run_id: String,
    pub node_id: String,
    pub attempt_id: String,
    pub generation: u64,
    pub node: WorkflowNode,
    pub binding: ExecutionBinding,
    pub session_id: Option<String>,
    pub input_receipts: Vec<ArtifactReceipt>,
    pub upstream: Vec<Handoff>,
    pub context: Value,
}

#[derive(Clone, Debug)]
pub enum Observation {
    Running,
    AwaitingApproval(PendingApproval),
    Completed(Handoff),
    ReviewCompleted {
        handoff: Handoff,
        receipt: ArtifactReceipt,
    },
    CompletedWithOutputs {
        handoff: Handoff,
        outputs: Option<Value>,
        selected_branch: Option<String>,
    },
    Failed(String),
    Unknown,
}

pub trait WorkflowExecutor: Send + Sync {
    fn resolve(
        &self,
        workspace: &std::path::Path,
        node: &WorkflowNode,
    ) -> Result<ExecutionBinding, String>;
    fn prepare(&self, request: &ExecutionRequest) -> Result<String, String>;
    fn dispatch(&self, request: &ExecutionRequest) -> Result<(), String>;
    fn inspect(&self, request: &ExecutionRequest) -> Result<Observation, String>;
    fn recover_review(&self, _request: &ExecutionRequest) -> Option<(Handoff, ArtifactReceipt)> {
        None
    }
    fn cancel(&self, request: &ExecutionRequest) -> Result<(), String>;
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum EngineKind {
    #[default]
    LangGraph,
    EvoFlow,
}

impl EngineKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::LangGraph => "langgraph",
            Self::EvoFlow => "evoflow",
        }
    }

    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "langgraph" => Ok(Self::LangGraph),
            "evoflow" => Ok(Self::EvoFlow),
            _ => Err(format!("Unsupported workflow engine: {value}")),
        }
    }
}

#[derive(Debug, Deserialize, Serialize, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Decision {
    pub schema_version: u32,
    pub engine: String,
    pub source_revision: String,
    pub ready: Vec<String>,
    pub blocked: Vec<String>,
    #[serde(default)]
    pub skipped: Vec<String>,
}
