/** Versioned, workspace-scoped workflow protocol shared by desktop and Gateway. */
export interface WorkflowDefinition {
  schemaVersion: 1 | 2;
  title: string;
  goal: string;
  inputsSchema?: WorkflowInputField[];
  defaultInputs?: Record<string, unknown>;
  nodes: WorkflowNode[];
  canvas?: { positions: Record<string, { x: number; y: number }> };
  limits: WorkflowLimits;
}

export interface WorkflowInputField {
  key: string;
  label: string;
  fieldType: "string" | "number" | "boolean" | "json" | "filePath";
  required?: boolean;
  defaultValue?: unknown;
  description?: string | null;
}

export interface WorkflowLimits {
  maxParallelNodes: number;
  maxNodes: number;
  maxAttempts: number;
  maxAssignments: number;
}

export type WorkflowModelPolicy =
  | { kind: "inherit-expert" }
  | { kind: "pinned"; modelId: string; variant: string | null };

export interface WorkflowBranchCondition {
  sourceNode: string;
  branchId: string;
}

export interface WorkflowIfElseBranch {
  id: string;
  label: string;
  condition: string;
}

export interface WorkflowOutputContract {
  artifacts: string[];
  requireEvidence: boolean;
}

export interface WorkflowArtifactInput {
  path: string;
  description: string;
}

export type WorkflowErrorBehavior = "fail" | "continue";
export interface WorkflowRetryPolicy {
  maxRetries: number;
  backoffMs: number;
}

export type WorkflowNode =
  | {
      kind: "agent";
      id: string;
      expertId: string;
      goal: string;
      model: WorkflowModelPolicy;
      dependsOn: string[];
      when?: WorkflowBranchCondition | null;
      skills?: string[];
      inputs: WorkflowArtifactInput[];
      viewpoint: string | null;
      outputContract: WorkflowOutputContract;
      onError?: WorkflowErrorBehavior;
      retryPolicy?: WorkflowRetryPolicy;
    }
  | {
      kind: "llm";
      id: string;
      dependsOn: string[];
      when?: WorkflowBranchCondition | null;
      model: WorkflowModelPolicy;
      systemPrompt?: string | null;
      userPrompt: string;
      temperature?: number | null;
      responseSchema?: Record<string, unknown> | null;
      inputs?: WorkflowArtifactInput[];
      outputContract?: WorkflowOutputContract;
      onError?: WorkflowErrorBehavior;
      retryPolicy?: WorkflowRetryPolicy;
    }
  | {
      kind: "code";
      id: string;
      dependsOn: string[];
      when?: WorkflowBranchCondition | null;
      language: "python" | "r" | "shell";
      script?: string | null;
      scriptPath?: string | null;
      args?: string[];
      inputs?: WorkflowArtifactInput[];
      outputContract?: WorkflowOutputContract;
      timeoutSec?: number | null;
      onError?: WorkflowErrorBehavior;
      retryPolicy?: WorkflowRetryPolicy;
    }
  | {
      kind: "tool";
      id: string;
      dependsOn: string[];
      when?: WorkflowBranchCondition | null;
      serverId: string;
      toolName: string;
      arguments?: Record<string, unknown>;
      outputContract?: WorkflowOutputContract;
      onError?: WorkflowErrorBehavior;
      retryPolicy?: WorkflowRetryPolicy;
    }
  | {
      kind: "http";
      id: string;
      dependsOn: string[];
      when?: WorkflowBranchCondition | null;
      method: "GET" | "POST" | "PUT" | "PATCH" | "DELETE";
      url: string;
      headers?: Record<string, string>;
      query?: Record<string, string>;
      body?: unknown;
      extractJsonPath?: string | null;
      timeoutSec?: number | null;
      outputContract?: WorkflowOutputContract;
      onError?: WorkflowErrorBehavior;
      retryPolicy?: WorkflowRetryPolicy;
    }
  | {
      kind: "template";
      id: string;
      dependsOn: string[];
      when?: WorkflowBranchCondition | null;
      template: "join" | "jinja" | "json_extract";
      joinMode?: "all" | "any_settled";
      source?: string | null;
      onError?: WorkflowErrorBehavior;
      retryPolicy?: WorkflowRetryPolicy;
    }
  | {
      kind: "if_else";
      id: string;
      dependsOn: string[];
      when?: WorkflowBranchCondition | null;
      branches: WorkflowIfElseBranch[];
      defaultBranchId: string;
    }
  | {
      kind: "loop";
      id: string;
      dependsOn: string[];
      when?: WorkflowBranchCondition | null;
      mode: "for_each" | "while";
      itemsExpr?: string | null;
      conditionExpr?: string | null;
      maxIterations: number;
      bodyNodes: WorkflowNode[];
      outputContract?: WorkflowOutputContract;
      onError?: WorkflowErrorBehavior;
      retryPolicy?: WorkflowRetryPolicy;
    }
  | {
      kind: "human_gate";
      id: string;
      dependsOn: string[];
      when?: WorkflowBranchCondition | null;
      prompt: string;
      reviewArtifacts?: string[];
      formFields?: WorkflowInputField[];
    }
  | {
      kind: "subworkflow";
      id: string;
      dependsOn: string[];
      when?: WorkflowBranchCondition | null;
      workflowId: string;
      scope: "project" | "builtin";
      inputMapping?: Record<string, string>;
      onError?: WorkflowErrorBehavior;
      retryPolicy?: WorkflowRetryPolicy;
    };

export interface WorkflowDraft {
  id: string;
  revision: number;
  definition: WorkflowDefinition;
  updatedAt: number;
}

export interface SavedWorkflow {
  id: string;
  scope: "project" | "builtin";
  version: number;
  definition: WorkflowDefinition;
  updatedAt: number;
}

export interface SaveWorkflowInput {
  id?: string;
  scope: "project" | "builtin";
  definition: WorkflowDefinition;
  expectedVersion?: number;
}

export type WorkflowEngineId = "langgraph" | "evoflow";

export interface WorkflowEngineDriverStatus {
  schemaVersion: 1;
  engine: WorkflowEngineId;
  sourceRevision: string;
  ready: boolean;
  error: string | null;
  installationState?: "not_installed" | "installing" | "ready" | "failed";
  installationPhase?: string | null;
  packageVersion?: string | null;
  pythonVersion?: string | null;
  downloadedBytes?: number | null;
  totalBytes?: number | null;
  packageName?: string | null;
  wholeSdkImport?: boolean;
}

export interface WorkflowEngineStatus extends WorkflowEngineDriverStatus {
  defaultEngine?: WorkflowEngineId;
  engines?: Record<WorkflowEngineId, WorkflowEngineDriverStatus>;
}

export interface WorkflowRevision {
  id: string;
  draftId: string;
  draftRevision: number;
  definition: WorkflowDefinition;
  publishedAt: number;
}

export type WorkflowNodeStatus =
  | "queued" | "preparing" | "dispatching" | "running" | "awaiting_approval"
  | "cancelling" | "complete" | "skipped" | "failed" | "blocked" | "interrupted"
  | "recovery_required" | "cancelled";
export type WorkflowRunStatus =
  | "running" | "pausing" | "paused" | "cancelling" | "cancelled"
  | "complete" | "failed" | "recovery_required";

export interface WorkflowArtifactReceipt { path: string; sha256: string; size: number }
export interface WorkflowBinding {
  expertId: string;
  modelId: string;
  variant: string | null;
  configurationFingerprint: string;
  profileRevision: string;
  runtimeVersion: string;
}
export interface WorkflowHandoff {
  protocol: string;
  schemaVersion: number;
  assignmentId: string;
  status: "complete" | "partial" | "blocked";
  summary: string;
  evidence: ({ kind: "artifact"; path: string; description: string } | { kind: "source"; url: string; description: string })[];
  artifacts: string[];
  limitations: string[];
}
export interface WorkflowPendingApproval {
  requestId: string;
  action: string;
  resources: string[];
  kind?: "permission" | "human_gate";
  prompt?: string | null;
  formFields?: WorkflowInputField[];
}
export interface WorkflowAttempt {
  id: string;
  index: number;
  generation: number;
  status: WorkflowNodeStatus;
  sessionId: string | null;
  createdAt: number;
  updatedAt: number;
  inputReceipts: WorkflowArtifactReceipt[];
  handoff: WorkflowHandoff | null;
  artifacts: WorkflowArtifactReceipt[];
  pendingApproval: WorkflowPendingApproval | null;
  error: string | null;
  outputs?: Record<string, unknown> | null;
  selectedBranch?: string | null;
}
export interface WorkflowNodeExecution {
  node: WorkflowNode;
  status: WorkflowNodeStatus;
  binding: WorkflowBinding | null;
  attempts: WorkflowAttempt[];
  error: string | null;
  reusedFrom: string | null;
}
export interface WorkflowSnapshot {
  schemaVersion: 1;
  engine: string;
  sourceRevision?: string | null;
  schedulerError?: string | null;
  runId: string;
  revisionId: string;
  parentRunId: string | null;
  title: string;
  goal: string;
  status: WorkflowRunStatus;
  control: "running" | "paused" | "cancelled";
  limits: WorkflowLimits;
  assignmentsStarted: number;
  inputs?: Record<string, unknown>;
  approvedLeases?: string[];
  thermalCompletion?: { sessionId: string; primaryAgent: string; delivered: boolean };
  nodes: WorkflowNodeExecution[];
  sequence: number;
  createdAt: number;
  updatedAt: number;
}
export interface WorkflowEvent {
  schemaVersion: 1;
  runId: string;
  sequence: number;
  timestamp: number;
  kind: string;
  nodeId: string | null;
  attemptId: string | null;
  message: string;
}
export interface WorkflowExpert { id: string; description: string; model: string | null; mode: "subagent" }
export interface WorkflowCapabilityNodeKind { kind: string; category: string; description: string }
export interface WorkflowCapabilities {
  schemaVersion: 1;
  engineStatus: WorkflowEngineStatus;
  experts: WorkflowExpert[];
  skills: Array<{ name?: string; description?: string }>;
  mcpServers: Array<{ id: string; status?: unknown; type?: string; tools?: unknown[] }>;
  nodeKinds: WorkflowCapabilityNodeKind[];
}
export interface WorkflowValidationResult {
  valid: boolean;
  errors: string[];
  warnings: string[];
}
export interface WorkflowRunExport {
  schemaVersion: 1;
  engine: string;
  exportedAt: number;
  snapshot: WorkflowSnapshot;
  revision: WorkflowRevision;
  events: WorkflowEvent[];
}
export interface WorkflowBackup {
  schemaVersion: 1;
  engine: string;
  createdAt: number;
  database: WorkflowArtifactReceipt;
  runWatermarks: { runId: string; sequence: number; status: WorkflowRunStatus }[];
}
export interface WorkflowNodeTestResult {
  status: "complete" | "needs_approval";
  outputs?: Record<string, unknown> | null;
  selectedBranch?: string | null;
  handoff?: WorkflowHandoff | null;
  artifacts?: WorkflowArtifactReceipt[];
  pendingApproval?: WorkflowPendingApproval | null;
}
export type WorkflowControl =
  | { kind: "pause" } | { kind: "resume" } | { kind: "cancel" }
  | { kind: "retry"; nodeId: string }
  | { kind: "acknowledgeInterruption"; nodeId: string }
  | { kind: "replyApproval"; nodeId: string; requestId: string; approved: boolean; payload?: Record<string, unknown> | null; leaseScope?: "once" | "run" };

export interface WorkflowTransport {
  request(operation: string, input: unknown, workspace?: string): Promise<unknown>;
}

function object(value: unknown): Record<string, unknown> {
  if (typeof value !== "object" || value === null || Array.isArray(value)) throw new Error("Invalid workflow response object");
  return Object.fromEntries(Object.entries(value));
}
function text(value: unknown): string {
  if (typeof value !== "string") throw new Error("Invalid workflow response text");
  return value;
}
function optionalText(value: unknown): string | null {
  return value === undefined || value === null ? null : text(value);
}
function number(value: unknown): number {
  if (typeof value !== "number" || !Number.isSafeInteger(value) || value < 0) throw new Error("Invalid workflow response number");
  return value;
}
function boolean(value: unknown): boolean {
  if (typeof value !== "boolean") throw new Error("Invalid workflow response boolean");
  return value;
}
function array(value: unknown): unknown[] {
  if (!Array.isArray(value)) throw new Error("Invalid workflow response list");
  return value;
}
function strings(value: unknown): string[] { return array(value).map(text); }
function stringMap(value: unknown): Record<string, string> {
  const entry = object(value);
  return Object.fromEntries(Object.entries(entry).map(([k, v]) => [k, text(v)]));
}
function nullable<T>(value: unknown, parse: (entry: unknown) => T): T | null { return value === null ? null : parse(value); }
function schema(value: unknown): 1 {
  if (value !== 1) throw new Error("Unsupported workflow schema version");
  return value;
}
function definitionSchema(value: unknown): 1 | 2 {
  if (value !== 1 && value !== 2) throw new Error("Unsupported workflow schema version");
  return value;
}
function literal<T extends string>(value: unknown, choices: readonly T[]): T {
  const result = choices.find((item) => item === value);
  if (result === undefined) throw new Error("Invalid workflow response state");
  return result;
}
function limits(value: unknown): WorkflowLimits {
  const entry = object(value);
  return { maxParallelNodes: number(entry.maxParallelNodes), maxNodes: number(entry.maxNodes), maxAttempts: number(entry.maxAttempts), maxAssignments: number(entry.maxAssignments) };
}
function modelPolicy(value: unknown): WorkflowModelPolicy {
  const entry = object(value);
  if (entry.kind === "inherit-expert") return { kind: entry.kind };
  if (entry.kind === "pinned") return { kind: entry.kind, modelId: text(entry.modelId), variant: nullable(entry.variant, text) };
  throw new Error("Unsupported workflow model policy");
}
function branchCondition(value: unknown): WorkflowBranchCondition | null {
  if (value === undefined || value === null) return null;
  const entry = object(value);
  return { sourceNode: text(entry.sourceNode), branchId: text(entry.branchId) };
}
function inputField(value: unknown): WorkflowInputField {
  const entry = object(value);
  return {
    key: text(entry.key),
    label: text(entry.label),
    fieldType: entry.fieldType === undefined ? "string" : literal(entry.fieldType, ["string", "number", "boolean", "json", "filePath"]),
    required: entry.required === undefined ? false : boolean(entry.required),
    ...(entry.defaultValue !== undefined ? { defaultValue: entry.defaultValue } : {}),
    ...(entry.description !== undefined ? { description: optionalText(entry.description) } : {}),
  };
}
function artifactInputs(value: unknown): WorkflowArtifactInput[] {
  if (value === undefined) return [];
  return array(value).map((input) => { const item = object(input); return { path: text(item.path), description: text(item.description) }; });
}
function outputContract(value: unknown): WorkflowOutputContract {
  if (value === undefined) return { artifacts: [], requireEvidence: false };
  const contract = object(value);
  return {
    artifacts: contract.artifacts === undefined ? [] : strings(contract.artifacts),
    requireEvidence: contract.requireEvidence === undefined ? false : boolean(contract.requireEvidence),
  };
}
function retryPolicy(value: unknown): WorkflowRetryPolicy {
  const entry = object(value);
  return {
    maxRetries: entry.maxRetries === undefined ? 0 : number(entry.maxRetries),
    backoffMs: entry.backoffMs === undefined ? 1000 : number(entry.backoffMs),
  };
}
function node(value: unknown): WorkflowNode {
  const entry = object(value);
  const common = {
    id: text(entry.id),
    dependsOn: entry.dependsOn === undefined ? [] : strings(entry.dependsOn),
    ...(entry.when !== undefined ? { when: branchCondition(entry.when) } : {}),
    ...(entry.onError !== undefined ? { onError: literal<WorkflowErrorBehavior>(entry.onError, ["fail", "continue"]) } : {}),
    ...(entry.retryPolicy !== undefined && entry.retryPolicy !== null ? { retryPolicy: retryPolicy(entry.retryPolicy) } : {}),
  };
  switch (entry.kind) {
    case "agent":
      return {
        ...common,
        kind: "agent",
        expertId: text(entry.expertId),
        goal: text(entry.goal),
        model: entry.model === undefined ? { kind: "inherit-expert" } : modelPolicy(entry.model),
        ...(entry.skills !== undefined ? { skills: strings(entry.skills) } : {}),
        inputs: artifactInputs(entry.inputs),
        viewpoint: entry.viewpoint === undefined ? null : nullable(entry.viewpoint, text),
        outputContract: outputContract(entry.outputContract),
      };
    case "llm":
      return {
        ...common,
        kind: "llm",
        model: entry.model === undefined ? { kind: "inherit-expert" } : modelPolicy(entry.model),
        ...(entry.systemPrompt !== undefined ? { systemPrompt: optionalText(entry.systemPrompt) } : {}),
        userPrompt: text(entry.userPrompt),
        ...(entry.temperature !== undefined && entry.temperature !== null ? { temperature: Number(entry.temperature) } : {}),
        ...(entry.responseSchema !== undefined && entry.responseSchema !== null ? { responseSchema: object(entry.responseSchema) } : {}),
        inputs: artifactInputs(entry.inputs),
        outputContract: outputContract(entry.outputContract),
      };
    case "code":
      return {
        ...common,
        kind: "code",
        language: literal(entry.language, ["python", "r", "shell"]),
        ...(entry.script !== undefined ? { script: optionalText(entry.script) } : {}),
        ...(entry.scriptPath !== undefined ? { scriptPath: optionalText(entry.scriptPath) } : {}),
        ...(entry.args !== undefined ? { args: strings(entry.args) } : {}),
        inputs: artifactInputs(entry.inputs),
        outputContract: outputContract(entry.outputContract),
        ...(entry.timeoutSec !== undefined && entry.timeoutSec !== null ? { timeoutSec: number(entry.timeoutSec) } : {}),
      };
    case "tool":
      return {
        ...common,
        kind: "tool",
        serverId: text(entry.serverId),
        toolName: text(entry.toolName),
        ...(entry.arguments !== undefined ? { arguments: object(entry.arguments) } : {}),
        outputContract: outputContract(entry.outputContract),
      };
    case "http":
      return {
        ...common,
        kind: "http",
        method: entry.method === undefined ? "GET" : literal(entry.method, ["GET", "POST", "PUT", "PATCH", "DELETE"]),
        url: text(entry.url),
        ...(entry.headers !== undefined ? { headers: stringMap(entry.headers) } : {}),
        ...(entry.query !== undefined ? { query: stringMap(entry.query) } : {}),
        ...(entry.body !== undefined ? { body: entry.body } : {}),
        ...(entry.extractJsonPath !== undefined ? { extractJsonPath: optionalText(entry.extractJsonPath) } : {}),
        ...(entry.timeoutSec !== undefined && entry.timeoutSec !== null ? { timeoutSec: number(entry.timeoutSec) } : {}),
        outputContract: outputContract(entry.outputContract),
      };
    case "template":
      return {
        ...common,
        kind: "template",
        template: literal(entry.template, ["join", "jinja", "json_extract"]),
        ...(entry.joinMode !== undefined ? { joinMode: literal<"all" | "any_settled">(entry.joinMode, ["all", "any_settled"]) } : {}),
        ...(entry.source !== undefined ? { source: optionalText(entry.source) } : {}),
      };
    case "if_else":
      return {
        ...common,
        kind: "if_else",
        branches: array(entry.branches).map((item) => {
          const b = object(item);
          return { id: text(b.id), label: text(b.label), condition: text(b.condition) };
        }),
        defaultBranchId: text(entry.defaultBranchId),
      };
    case "loop":
      return {
        ...common,
        kind: "loop",
        mode: literal(entry.mode, ["for_each", "while"]),
        ...(entry.itemsExpr !== undefined ? { itemsExpr: optionalText(entry.itemsExpr) } : {}),
        ...(entry.conditionExpr !== undefined ? { conditionExpr: optionalText(entry.conditionExpr) } : {}),
        maxIterations: entry.maxIterations === undefined ? 5 : number(entry.maxIterations),
        bodyNodes: array(entry.bodyNodes).map(node),
        outputContract: outputContract(entry.outputContract),
      };
    case "human_gate":
      return {
        ...common,
        kind: "human_gate",
        prompt: text(entry.prompt),
        ...(entry.reviewArtifacts !== undefined ? { reviewArtifacts: strings(entry.reviewArtifacts) } : {}),
        ...(entry.formFields !== undefined ? { formFields: array(entry.formFields).map(inputField) } : {}),
      };
    case "subworkflow":
      return {
        ...common,
        kind: "subworkflow",
        workflowId: text(entry.workflowId),
        scope: entry.scope === undefined ? "project" : literal(entry.scope, ["project", "builtin"]),
        ...(entry.inputMapping !== undefined ? { inputMapping: stringMap(entry.inputMapping) } : {}),
      };
    default:
      throw new Error("Unsupported workflow node kind");
  }
}
export function parseWorkflowDefinition(value: unknown): WorkflowDefinition {
  const entry = object(value);
  const canvas = entry.canvas === undefined || entry.canvas === null ? undefined : object(entry.canvas);
  const positions = canvas === undefined ? undefined : Object.fromEntries(Object.entries(object(canvas.positions)).map(([id, value]) => {
    const position = object(value);
    if (typeof position.x !== "number" || !Number.isFinite(position.x) || Math.abs(position.x) > 100000 || typeof position.y !== "number" || !Number.isFinite(position.y) || Math.abs(position.y) > 100000) throw new Error("Invalid workflow canvas position");
    return [id, { x: position.x, y: position.y }];
  }));
  return {
    schemaVersion: definitionSchema(entry.schemaVersion),
    title: text(entry.title),
    goal: text(entry.goal),
    ...(entry.inputsSchema !== undefined ? { inputsSchema: array(entry.inputsSchema).map(inputField) } : {}),
    ...(entry.defaultInputs !== undefined && entry.defaultInputs !== null ? { defaultInputs: object(entry.defaultInputs) } : {}),
    nodes: array(entry.nodes).map(node),
    limits: limits(entry.limits),
    ...(positions === undefined ? {} : { canvas: { positions } }),
  };
}
function draft(value: unknown): WorkflowDraft {
  const entry = object(value);
  return { id: text(entry.id), revision: number(entry.revision), definition: parseWorkflowDefinition(entry.definition), updatedAt: number(entry.updatedAt) };
}
function savedWorkflow(value: unknown): SavedWorkflow {
  const entry = object(value);
  return { id: text(entry.id), scope: literal(entry.scope, ["project", "builtin"]), version: number(entry.version), definition: parseWorkflowDefinition(entry.definition), updatedAt: number(entry.updatedAt) };
}
function engineDriverStatus(value: unknown): WorkflowEngineDriverStatus {
  const entry = object(value);
  return {
    schemaVersion: schema(entry.schemaVersion), engine: literal<WorkflowEngineId>(entry.engine, ["langgraph", "evoflow"]), sourceRevision: text(entry.sourceRevision), ready: boolean(entry.ready), error: nullable(entry.error, text),
    ...(entry.installationState === undefined ? {} : { installationState: literal<NonNullable<WorkflowEngineStatus["installationState"]>>(entry.installationState, ["not_installed", "installing", "ready", "failed"]) }),
    ...(entry.installationPhase === undefined ? {} : { installationPhase: nullable(entry.installationPhase, text) }),
    ...(entry.packageVersion === undefined ? {} : { packageVersion: nullable(entry.packageVersion, text) }),
    ...(entry.pythonVersion === undefined ? {} : { pythonVersion: nullable(entry.pythonVersion, text) }),
    ...(entry.downloadedBytes === undefined ? {} : { downloadedBytes: nullable(entry.downloadedBytes, number) }),
    ...(entry.totalBytes === undefined ? {} : { totalBytes: nullable(entry.totalBytes, number) }),
    ...(entry.packageName === undefined ? {} : { packageName: nullable(entry.packageName, text) }),
    ...(entry.wholeSdkImport === undefined ? {} : { wholeSdkImport: boolean(entry.wholeSdkImport) }),
  };
}
function engineStatus(value: unknown): WorkflowEngineStatus {
  const entry = object(value);
  const base = engineDriverStatus(value);
  const enginesRaw = entry.engines === undefined ? undefined : object(entry.engines);
  return {
    ...base,
    ...(entry.defaultEngine === undefined ? {} : { defaultEngine: literal<WorkflowEngineId>(entry.defaultEngine, ["langgraph", "evoflow"]) }),
    ...(enginesRaw === undefined ? {} : {
      engines: {
        langgraph: engineDriverStatus(enginesRaw.langgraph),
        evoflow: engineDriverStatus(enginesRaw.evoflow),
      },
    }),
  };
}
function revision(value: unknown): WorkflowRevision {
  const entry = object(value);
  return { id: text(entry.id), draftId: text(entry.draftId), draftRevision: number(entry.draftRevision), definition: parseWorkflowDefinition(entry.definition), publishedAt: number(entry.publishedAt) };
}
function receipt(value: unknown): WorkflowArtifactReceipt {
  const entry = object(value);
  return { path: text(entry.path), sha256: text(entry.sha256), size: number(entry.size) };
}
function binding(value: unknown): WorkflowBinding {
  const entry = object(value);
  return { expertId: text(entry.expertId), modelId: text(entry.modelId), variant: nullable(entry.variant, text), configurationFingerprint: text(entry.configurationFingerprint), profileRevision: text(entry.profileRevision), runtimeVersion: text(entry.runtimeVersion) };
}
function handoff(value: unknown): WorkflowHandoff {
  const entry = object(value);
  return {
    protocol: text(entry.protocol), schemaVersion: number(entry.schemaVersion), assignmentId: text(entry.assignmentId), status: literal(entry.status, ["complete", "partial", "blocked"]), summary: text(entry.summary),
    evidence: array(entry.evidence).map((evidence) => {
      const item = object(evidence);
      if (item.kind === "artifact") return { kind: item.kind, path: text(item.path), description: text(item.description) };
      if (item.kind === "source") return { kind: item.kind, url: text(item.url), description: text(item.description) };
      throw new Error("Invalid workflow evidence");
    }), artifacts: strings(entry.artifacts), limitations: strings(entry.limitations),
  };
}
function nodeStatus(value: unknown): WorkflowNodeStatus {
  return literal(value, ["queued", "preparing", "dispatching", "running", "awaiting_approval", "cancelling", "complete", "skipped", "failed", "blocked", "interrupted", "recovery_required", "cancelled"]);
}
function runStatus(value: unknown): WorkflowRunStatus { return literal(value, ["running", "pausing", "paused", "cancelling", "cancelled", "complete", "failed", "recovery_required"]); }
function attempt(value: unknown): WorkflowAttempt {
  const entry = object(value);
  return {
    id: text(entry.id), index: number(entry.index), generation: number(entry.generation), status: nodeStatus(entry.status), sessionId: nullable(entry.sessionId, text), createdAt: number(entry.createdAt), updatedAt: number(entry.updatedAt),
    inputReceipts: array(entry.inputReceipts).map(receipt), handoff: nullable(entry.handoff, handoff), artifacts: array(entry.artifacts).map(receipt), error: nullable(entry.error, text),
    ...(entry.outputs !== undefined ? { outputs: entry.outputs === null ? null : object(entry.outputs) } : {}),
    ...(entry.selectedBranch !== undefined ? { selectedBranch: optionalText(entry.selectedBranch) } : {}),
    pendingApproval: nullable(entry.pendingApproval, (value) => {
      const item = object(value);
      return {
        requestId: text(item.requestId),
        action: text(item.action),
        resources: strings(item.resources),
        ...(item.kind !== undefined ? { kind: literal<"permission" | "human_gate">(item.kind, ["permission", "human_gate"]) } : {}),
        ...(item.prompt !== undefined ? { prompt: optionalText(item.prompt) } : {}),
        ...(item.formFields !== undefined ? { formFields: array(item.formFields).map(inputField) } : {}),
      };
    }),
  };
}
function snapshot(value: unknown): WorkflowSnapshot {
  const entry = object(value);
  return {
    schemaVersion: schema(entry.schemaVersion), engine: text(entry.engine), runId: text(entry.runId), revisionId: text(entry.revisionId), parentRunId: nullable(entry.parentRunId, text), title: text(entry.title), goal: text(entry.goal),
    ...(entry.sourceRevision === undefined ? {} : { sourceRevision: nullable(entry.sourceRevision, text) }), ...(entry.schedulerError === undefined ? {} : { schedulerError: nullable(entry.schedulerError, text) }),
    status: runStatus(entry.status), control: literal(entry.control, ["running", "paused", "cancelled"]), limits: limits(entry.limits), assignmentsStarted: number(entry.assignmentsStarted),
    ...(entry.inputs !== undefined && entry.inputs !== null ? { inputs: object(entry.inputs) } : {}),
    ...(entry.approvedLeases !== undefined ? { approvedLeases: strings(entry.approvedLeases) } : {}),
    ...(entry.thermalCompletion == null ? {} : { thermalCompletion: (() => {
      const target = object(entry.thermalCompletion);
      return { sessionId: text(target.sessionId), primaryAgent: text(target.primaryAgent), delivered: boolean(target.delivered) };
    })() }),
    sequence: number(entry.sequence), createdAt: number(entry.createdAt), updatedAt: number(entry.updatedAt),
    nodes: array(entry.nodes).map((value) => { const item = object(value); return { node: node(item.node), status: nodeStatus(item.status), binding: nullable(item.binding, binding), attempts: array(item.attempts).map(attempt), error: nullable(item.error, text), reusedFrom: nullable(item.reusedFrom, text) }; }),
  };
}
function event(value: unknown): WorkflowEvent {
  const entry = object(value);
  return { schemaVersion: schema(entry.schemaVersion), runId: text(entry.runId), sequence: number(entry.sequence), timestamp: number(entry.timestamp), kind: text(entry.kind), nodeId: nullable(entry.nodeId, text), attemptId: nullable(entry.attemptId, text), message: text(entry.message) };
}
function parseExperts(list: unknown): WorkflowExpert[] {
  return array(list).map((value) => {
    const item = object(value);
    const model = item.model === null ? null : typeof item.model === "string" ? item.model : (() => { const selected = object(item.model); return `${text(selected.providerID)}/${text(selected.id)}`; })();
    return { id: text(item.id), description: item.description === null ? "" : text(item.description), model, mode: literal(item.mode, ["subagent"]) };
  });
}

/** Parses every host response once at the transport boundary. */
export class WorkflowClient {
  constructor(private readonly transport: WorkflowTransport, private readonly workspace?: string) {}
  private request(operation: string, input: unknown = {}): Promise<unknown> { return this.transport.request(operation, input, this.workspace); }
  async engineStatus(): Promise<WorkflowEngineStatus> { return engineStatus(await this.request("engineStatus")); }
  async installEngine(engine?: WorkflowEngineId): Promise<WorkflowEngineStatus> { return engineStatus(await this.request("installEngine", engine ? { engine } : {})); }
  async setDefaultEngine(engine: WorkflowEngineId): Promise<WorkflowEngineStatus> { return engineStatus(await this.request("setDefaultEngine", { engine })); }
  async library(): Promise<{ project: SavedWorkflow[]; builtin: SavedWorkflow[] }> {
    const entry = object(await this.request("library"));
    return { project: array(entry.project).map(savedWorkflow), builtin: array(entry.builtin).map(savedWorkflow) };
  }
  async save(input: SaveWorkflowInput): Promise<SavedWorkflow> { return savedWorkflow(await this.request("save", input)); }
  async promote(id: string, expectedVersion: number): Promise<SavedWorkflow> { return savedWorkflow(await this.request("promote", { id, expectedVersion })); }
  async startTemporary(definition: WorkflowDefinition, requestId: string, inputs?: Record<string, unknown>): Promise<WorkflowSnapshot> {
    return snapshot(await this.request("startTemporary", inputs ? { definition, requestId, inputs } : { definition, requestId }));
  }
  async generate(goal: string): Promise<WorkflowDefinition> { return parseWorkflowDefinition(await this.request("generate", { goal })); }
  async beginThermalResearch(goal: string): Promise<string> {
    return text(object(await this.request("beginThermalResearch", { goal })).sessionId);
  }
  async restartThermalResearch(runId: string, requestId: string): Promise<WorkflowSnapshot> {
    return snapshot(await this.request("restartThermalResearch", { runId, requestId }));
  }
  async capabilities(): Promise<WorkflowCapabilities> {
    const entry = object(await this.request("capabilities"));
    return {
      schemaVersion: schema(entry.schemaVersion),
      engineStatus: engineStatus(entry.engineStatus),
      experts: parseExperts(entry.experts),
      skills: array(entry.skills).map((item) => {
        const s = object(item);
        return { ...(s.name !== undefined ? { name: text(s.name) } : {}), ...(s.description !== undefined ? { description: text(s.description) } : {}) };
      }),
      mcpServers: array(entry.mcpServers).map((item) => {
        const m = object(item);
        return { id: text(m.id), ...(m.status !== undefined ? { status: m.status } : {}), ...(m.type !== undefined ? { type: text(m.type) } : {}), ...(m.tools !== undefined ? { tools: array(m.tools) } : {}) };
      }),
      nodeKinds: array(entry.nodeKinds).map((item) => {
        const k = object(item);
        return { kind: text(k.kind), category: text(k.category), description: text(k.description) };
      }),
    };
  }
  async validate(definition: WorkflowDefinition): Promise<WorkflowValidationResult> {
    const entry = object(await this.request("validate", { definition }));
    return { valid: boolean(entry.valid), errors: strings(entry.errors), warnings: strings(entry.warnings) };
  }
  async replyApproval(input: { runId: string; nodeId: string; requestId: string; approved: boolean; payload?: Record<string, unknown> | null; leaseScope?: "once" | "run" }): Promise<WorkflowSnapshot> {
    return snapshot(await this.request("replyApproval", input));
  }
  async testNode(input: {
    definition: WorkflowDefinition;
    nodeId: string;
    inputs?: Record<string, unknown>;
    priorOutputs?: Record<string, unknown>;
    approved?: boolean;
  }): Promise<WorkflowNodeTestResult> {
    const entry = object(await this.request("testNode", input));
    return {
      status: literal<"complete" | "needs_approval">(entry.status, ["complete", "needs_approval"]),
      ...(entry.outputs !== undefined ? { outputs: entry.outputs === null ? null : object(entry.outputs) } : {}),
      ...(entry.selectedBranch !== undefined ? { selectedBranch: optionalText(entry.selectedBranch) } : {}),
      ...(entry.handoff !== undefined ? { handoff: nullable(entry.handoff, handoff) } : {}),
      ...(entry.artifacts !== undefined ? { artifacts: array(entry.artifacts).map(receipt) } : {}),
      ...(entry.pendingApproval !== undefined && entry.pendingApproval !== null
        ? {
            pendingApproval: (() => {
              const p = object(entry.pendingApproval);
              return {
                requestId: text(p.requestId),
                action: text(p.action),
                resources: strings(p.resources),
                ...(p.kind !== undefined ? { kind: literal<"permission" | "human_gate">(p.kind, ["permission", "human_gate"]) } : {}),
                ...(p.prompt !== undefined ? { prompt: optionalText(p.prompt) } : {}),
                ...(p.formFields !== undefined ? { formFields: array(p.formFields).map(inputField) } : {}),
              };
            })(),
          }
        : {}),
    };
  }
  async list(): Promise<{ schemaVersion: 1; drafts: WorkflowDraft[]; runs: WorkflowSnapshot[] }> {
    const entry = object(await this.request("list"));
    return { schemaVersion: schema(entry.schemaVersion), drafts: array(entry.drafts).map(draft), runs: array(entry.runs).map(snapshot) };
  }
  async experts(): Promise<WorkflowExpert[]> {
    const entry = object(await this.request("experts"));
    return parseExperts(entry.experts);
  }
  async createDraft(definition: WorkflowDefinition): Promise<WorkflowDraft> { return draft(await this.request("createDraft", definition)); }
  async reviseDraft(draftId: string, expectedRevision: number, definition: WorkflowDefinition): Promise<WorkflowDraft> { return draft(await this.request("reviseDraft", { draftId, expectedRevision, definition })); }
  async publish(draftId: string, expectedRevision: number): Promise<WorkflowRevision> { return revision(await this.request("publish", { draftId, expectedRevision })); }
  async start(revisionId: string, requestId: string): Promise<WorkflowSnapshot> { return snapshot(await this.request("start", { revisionId, requestId })); }
  async inspect(runId: string): Promise<WorkflowSnapshot> { return snapshot(await this.request("inspect", { runId })); }
  async events(runId: string, afterSequence = 0): Promise<WorkflowEvent[]> { return array(await this.request("events", { runId, afterSequence })).map(event); }
  async control(runId: string, command: WorkflowControl): Promise<WorkflowSnapshot> { return snapshot(await this.request("control", { runId, command })); }
  async fork(input: { runId: string; revisionId: string; requestId: string; reuseSuccessful: boolean }): Promise<WorkflowSnapshot> { return snapshot(await this.request("fork", input)); }
  async export(runId: string): Promise<WorkflowRunExport> {
    const entry = object(await this.request("export", { runId }));
    return { schemaVersion: schema(entry.schemaVersion), engine: text(entry.engine), exportedAt: number(entry.exportedAt), snapshot: snapshot(entry.snapshot), revision: revision(entry.revision), events: array(entry.events).map(event) };
  }
  async backup(): Promise<WorkflowBackup> {
    const entry = object(await this.request("backup"));
    return { schemaVersion: schema(entry.schemaVersion), engine: text(entry.engine), createdAt: number(entry.createdAt), database: receipt(entry.database), runWatermarks: array(entry.runWatermarks).map((value) => { const item = object(value); return { runId: text(item.runId), sequence: number(item.sequence), status: runStatus(item.status) }; }) };
  }
}
