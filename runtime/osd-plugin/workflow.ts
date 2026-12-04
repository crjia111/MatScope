import { randomUUID } from "node:crypto";
import { readFileSync } from "node:fs";
import { createHash } from "node:crypto";

const TERMINAL_RUN_STATUSES = new Set(["complete", "failed", "cancelled", "recovery_required"]);
const WORKFLOW_APPROVAL_LOCATION =
  "Open the Workflows sidebar page in the same project, then Runs → Attention. Select the run by its title or ID. Review and respond to each pending approval in its node card.";

export const WORKFLOW_ORCHESTRATION_SYSTEM = [
  "You can assemble, validate, save, and run hybrid MatScope workflows (deterministic `code`, `tool`, `http`, `template`, `if_else`, `loop`, `human_gate`, `subworkflow`, plus `llm` and `agent` nodes).",
  "Load the `workflow-composer` skill and call `workflow_list_capabilities` before designing multi-step pipelines; prefer deterministic nodes for scripts, APIs, formatting, and branching.",
  "Host workflow approvals appear on the workflow run page. When a node is awaiting approval, give the user's localized navigation steps and the pending node names. The run can still be labeled Running.",
  WORKFLOW_APPROVAL_LOCATION,
].join("\n");

interface GatewayConnection {
  base: string;
  token: string;
}

function readGatewayConnection(): GatewayConnection {
  const gatewayFile = process.env.OPENSCIENCE_GATEWAY_FILE;
  if (!gatewayFile) {
    throw new Error("Workflow gateway connection is unavailable in this runtime");
  }
  const raw = readFileSync(gatewayFile, "utf8");
  let port = 0;
  let token = "";
  for (const line of raw.split(/\r?\n/)) {
    const trimmed = line.trim();
    const space = trimmed.indexOf(" ");
    if (space < 0) continue;
    const key = trimmed.slice(0, space);
    const value = trimmed.slice(space + 1).trim();
    if (key === "port") {
      const parsed = Number.parseInt(value, 10);
      if (Number.isInteger(parsed) && parsed > 0 && parsed <= 65535) port = parsed;
    } else if (key === "token") {
      token = value;
    }
  }
  if (!port || !token) {
    throw new Error("MatScope gateway is not listening yet; retry in a moment");
  }
  return { base: `http://127.0.0.1:${port}`, token };
}

async function workflowGatewayRequest<T = unknown>(
  operation: string,
  input: unknown,
  workspace: string,
  originSessionId: string,
): Promise<T> {
  const { base, token } = readGatewayConnection();
  const response = await fetch(`${base}/v1/workflows/request`, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      Authorization: `Bearer ${token}`,
      "X-OSD-Origin-Session": originSessionId,
    },
    body: JSON.stringify({ operation, input, workspace }),
  });
  const payload = (await response.json()) as Record<string, unknown>;
  if (!response.ok) {
    const message = typeof payload?.error === "string" ? payload.error : `Workflow request failed (${response.status})`;
    throw new Error(message);
  }
  return payload as T;
}

export async function startThermalResearch(
  workspace: string,
  origin: { sessionID: string; agent: string; messageID: string },
  guide: string,
  brief: unknown,
): Promise<string> {
  const guideSha256 = createHash("sha256").update(guide).digest("hex");
  const receipt = await workflowGatewayRequest<Record<string, unknown>>("startThermalResearch", {
    sessionId: origin.sessionID, agentId: origin.agent, messageId: origin.messageID, guideSha256, brief,
  }, workspace, origin.sessionID);
  return JSON.stringify({ runId: receipt.runId, status: receipt.status,
    nodeCount: Array.isArray(receipt.nodes) ? receipt.nodes.length : undefined, message:
    "The host owns the science operations. Show the run ID and planned node count. The originating session will receive the final review when the workflow settles.",
    approvalLocation: WORKFLOW_APPROVAL_LOCATION });
}

export async function submitThermalReview(workspace: string, sessionId: string): Promise<string> {
  const receipt = await workflowGatewayRequest("submitReview", { sessionId }, workspace, sessionId);
  return JSON.stringify(receipt);
}

function clampInt(value: unknown, fallback: number, min: number, max: number): number {
  if (typeof value !== "number" || !Number.isFinite(value)) return fallback;
  return Math.min(max, Math.max(min, Math.trunc(value)));
}

export interface ComposeWorkflowNodeInput {
  kind?: "agent" | "llm" | "code" | "tool" | "http" | "template" | "if_else" | "loop" | "human_gate" | "subworkflow";
  id: string;
  dependsOn?: string[];
  when?: { sourceNode: string; branchId: string } | null;
  expertId?: string;
  goal?: string;
  skills?: string[];
  viewpoint?: string | null;
  inputs?: Array<{ path: string; description: string }>;
  outputArtifacts?: string[];
  outputContract?: { artifacts?: string[]; requireEvidence?: boolean };
  requireEvidence?: boolean;
  model?: { kind: "inherit-expert" } | { kind: "pinned"; modelId: string; variant?: string | null };
  systemPrompt?: string | null;
  userPrompt?: string;
  temperature?: number | null;
  responseSchema?: Record<string, unknown> | null;
  language?: "python" | "r" | "shell";
  script?: string | null;
  scriptPath?: string | null;
  args?: string[];
  timeoutSec?: number | null;
  serverId?: string;
  toolName?: string;
  arguments?: Record<string, unknown>;
  method?: "GET" | "POST" | "PUT" | "PATCH" | "DELETE";
  url?: string;
  headers?: Record<string, string>;
  query?: Record<string, string>;
  body?: unknown;
  extractJsonPath?: string | null;
  template?: "join" | "jinja" | "json_extract";
  joinMode?: "all" | "any_settled";
  source?: string | null;
  branches?: Array<{ id: string; label: string; condition: string }>;
  defaultBranchId?: string;
  mode?: "for_each" | "while";
  itemsExpr?: string | null;
  conditionExpr?: string | null;
  maxIterations?: number;
  bodyNodes?: ComposeWorkflowNodeInput[];
  prompt?: string;
  reviewArtifacts?: string[];
  formFields?: Array<{ key: string; label: string; fieldType?: string; required?: boolean; defaultValue?: unknown; description?: string | null }>;
  workflowId?: string;
  scope?: "project" | "builtin";
  inputMapping?: Record<string, string>;
  onError?: "fail" | "continue";
  retryPolicy?: { maxRetries?: number; backoffMs?: number };
}

export interface ComposeWorkflowInput {
  schemaVersion?: 1 | 2;
  title: string;
  goal: string;
  inputsSchema?: Array<{ key: string; label: string; fieldType?: string; required?: boolean; defaultValue?: unknown; description?: string | null }>;
  defaultInputs?: Record<string, unknown>;
  inputs?: Record<string, unknown>;
  nodes: ComposeWorkflowNodeInput[];
  limits?: {
    maxParallelNodes?: number;
    maxNodes?: number;
    maxAttempts?: number;
    maxAssignments?: number;
  };
  wait?: boolean;
  waitForApproval?: boolean;
  timeoutSeconds?: number;
}

function normalizeModel(model?: ComposeWorkflowNodeInput["model"]) {
  return model && model.kind === "pinned"
    ? { kind: "pinned" as const, modelId: String(model.modelId), variant: model.variant ?? null }
    : { kind: "inherit-expert" as const };
}

function normalizeOutputContract(node: ComposeWorkflowNodeInput) {
  const artifacts = Array.isArray(node.outputContract?.artifacts)
    ? node.outputContract.artifacts.map(String)
    : Array.isArray(node.outputArtifacts)
      ? node.outputArtifacts.map(String)
      : [];
  const requireEvidence = Boolean(node.outputContract?.requireEvidence ?? node.requireEvidence);
  return { artifacts, requireEvidence };
}

function normalizeNode(node: ComposeWorkflowNodeInput): Record<string, unknown> {
  const id = String(node.id ?? "").trim();
  const dependsOn = Array.isArray(node.dependsOn) ? node.dependsOn.map(String) : [];
  const when = node.when ? { sourceNode: String(node.when.sourceNode), branchId: String(node.when.branchId) } : undefined;
  const retryPolicy =
    node.retryPolicy && typeof node.retryPolicy === "object"
      ? {
          maxRetries: clampInt(node.retryPolicy.maxRetries, 1, 0, 3),
          backoffMs: clampInt(node.retryPolicy.backoffMs, 1000, 100, 10_000),
        }
      : undefined;
  const base = {
    id,
    dependsOn,
    ...(when ? { when } : {}),
    ...(node.onError === "continue" ? { onError: "continue" as const } : {}),
    ...(retryPolicy ? { retryPolicy } : {}),
  };
  const kind = node.kind ?? "agent";

  switch (kind) {
    case "template":
      return {
        ...base,
        kind: "template",
        template: node.template ?? "join",
        ...(node.joinMode ? { joinMode: node.joinMode } : {}),
        ...(node.source !== undefined ? { source: node.source } : {}),
      };
    case "llm":
      return {
        ...base,
        kind: "llm",
        model: normalizeModel(node.model),
        ...(node.systemPrompt !== undefined ? { systemPrompt: node.systemPrompt } : {}),
        userPrompt: String(node.userPrompt ?? node.goal ?? "").trim(),
        ...(node.temperature !== undefined ? { temperature: node.temperature } : {}),
        ...(node.responseSchema !== undefined ? { responseSchema: node.responseSchema } : {}),
        inputs: Array.isArray(node.inputs) ? node.inputs.map((i) => ({ path: String(i.path), description: String(i.description) })) : [],
        outputContract: normalizeOutputContract(node),
      };
    case "code":
      return {
        ...base,
        kind: "code",
        language: node.language ?? "python",
        ...(node.script !== undefined ? { script: node.script } : {}),
        ...(node.scriptPath !== undefined ? { scriptPath: node.scriptPath } : {}),
        ...(Array.isArray(node.args) ? { args: node.args.map(String) } : {}),
        inputs: Array.isArray(node.inputs) ? node.inputs.map((i) => ({ path: String(i.path), description: String(i.description) })) : [],
        outputContract: normalizeOutputContract(node),
        ...(node.timeoutSec !== undefined ? { timeoutSec: node.timeoutSec } : {}),
      };
    case "tool":
      return {
        ...base,
        kind: "tool",
        serverId: String(node.serverId ?? "matscope").trim(),
        toolName: String(node.toolName ?? "").trim(),
        arguments: node.arguments && typeof node.arguments === "object" ? node.arguments : {},
        outputContract: normalizeOutputContract(node),
      };
    case "http":
      return {
        ...base,
        kind: "http",
        method: node.method ?? "GET",
        url: String(node.url ?? "").trim(),
        ...(node.headers ? { headers: node.headers } : {}),
        ...(node.query ? { query: node.query } : {}),
        ...(node.body !== undefined ? { body: node.body } : {}),
        ...(node.extractJsonPath !== undefined ? { extractJsonPath: node.extractJsonPath } : {}),
        ...(node.timeoutSec !== undefined ? { timeoutSec: node.timeoutSec } : {}),
        outputContract: normalizeOutputContract(node),
      };
    case "if_else":
      return {
        ...base,
        kind: "if_else",
        branches: Array.isArray(node.branches) ? node.branches : [],
        defaultBranchId: String(node.defaultBranchId ?? "default").trim(),
      };
    case "loop":
      return {
        ...base,
        kind: "loop",
        mode: node.mode ?? "for_each",
        ...(node.itemsExpr !== undefined ? { itemsExpr: node.itemsExpr } : {}),
        ...(node.conditionExpr !== undefined ? { conditionExpr: node.conditionExpr } : {}),
        maxIterations: clampInt(node.maxIterations, 5, 1, 20),
        bodyNodes: Array.isArray(node.bodyNodes) ? node.bodyNodes.map(normalizeNode) : [],
        outputContract: normalizeOutputContract(node),
      };
    case "human_gate":
      return {
        ...base,
        kind: "human_gate",
        prompt: String(node.prompt ?? node.goal ?? "").trim(),
        ...(Array.isArray(node.reviewArtifacts) ? { reviewArtifacts: node.reviewArtifacts.map(String) } : {}),
        ...(Array.isArray(node.formFields) ? { formFields: node.formFields } : {}),
      };
    case "subworkflow":
      return {
        ...base,
        kind: "subworkflow",
        workflowId: String(node.workflowId ?? "").trim(),
        scope: node.scope ?? "project",
        ...(node.inputMapping ? { inputMapping: node.inputMapping } : {}),
      };
    case "agent":
    default:
      return {
        ...base,
        kind: "agent",
        expertId: String(node.expertId ?? "").trim(),
        goal: String(node.goal ?? "").trim(),
        model: normalizeModel(node.model),
        ...(Array.isArray(node.skills) && node.skills.length > 0 ? { skills: node.skills.map(String) } : {}),
        inputs: Array.isArray(node.inputs)
          ? node.inputs.map((item) => ({ path: String(item.path), description: String(item.description) }))
          : [],
        viewpoint: typeof node.viewpoint === "string" && node.viewpoint.trim() ? node.viewpoint.trim() : null,
        outputContract: normalizeOutputContract(node),
      };
  }
}

export function normalizeWorkflowDefinition(raw: ComposeWorkflowInput) {
  const title = String(raw.title ?? "").trim();
  const goal = String(raw.goal ?? "").trim();
  if (!title || !goal) throw new Error("Workflow title and goal are required");
  if (!Array.isArray(raw.nodes) || raw.nodes.length === 0) {
    throw new Error("Workflow must contain at least one node");
  }
  const nodes = raw.nodes.map(normalizeNode);
  const hasV2Nodes = nodes.some(
    (n) => n.kind !== "agent" && !(n.kind === "template" && n.template === "join" && !n.when && !n.joinMode),
  );
  const schemaVersion = raw.schemaVersion ?? (hasV2Nodes || raw.inputsSchema?.length || raw.defaultInputs ? 2 : 1);
  const maxNodes = clampInt(raw.limits?.maxNodes, Math.max(12, nodes.length), nodes.length, 64);

  return {
    schemaVersion,
    title,
    goal,
    ...(Array.isArray(raw.inputsSchema) && raw.inputsSchema.length > 0 ? { inputsSchema: raw.inputsSchema } : {}),
    ...(raw.defaultInputs ? { defaultInputs: raw.defaultInputs } : {}),
    nodes,
    limits: {
      maxParallelNodes: clampInt(raw.limits?.maxParallelNodes, 2, 1, 8),
      maxNodes,
      maxAttempts: clampInt(raw.limits?.maxAttempts, 2, 1, 5),
      maxAssignments: clampInt(raw.limits?.maxAssignments, Math.max(24, nodes.length * 2), 1, 1000),
    },
  };
}

function summarizeSnapshot(snapshot: Record<string, any>) {
  const nodes = Array.isArray(snapshot.nodes)
    ? snapshot.nodes.map((entry: Record<string, any>) => {
        const attempts = Array.isArray(entry.attempts) ? entry.attempts : [];
        const latest = attempts[attempts.length - 1] as Record<string, any> | undefined;
        return {
          id: entry.node?.id,
          kind: entry.node?.kind,
          expertId: entry.node?.expertId ?? null,
          status: entry.status,
          error: entry.error ?? null,
          sessionId: latest?.sessionId ?? null,
          pendingApproval: latest?.pendingApproval ?? null,
          handoff: latest?.handoff ?? null,
          outputs: latest?.outputs ?? null,
          selectedBranch: latest?.selectedBranch ?? null,
          artifacts: latest?.artifacts ?? [],
        };
      })
    : [];
  return {
    runId: snapshot.runId,
    engine: snapshot.engine,
    title: snapshot.title,
    status: snapshot.status,
    control: snapshot.control,
    assignmentsStarted: snapshot.assignmentsStarted,
    schedulerError: snapshot.schedulerError ?? null,
    ...(nodes.some((node) => node.status === "awaiting_approval" && node.pendingApproval)
      ? { approvalLocation: WORKFLOW_APPROVAL_LOCATION } : {}),
    nodes,
  };
}

const sleep = (ms: number, signal?: AbortSignal) =>
  new Promise<void>((resolve, reject) => {
    if (signal?.aborted) {
      reject(new Error("Workflow wait aborted"));
      return;
    }
    const timer = setTimeout(() => {
      signal?.removeEventListener("abort", onAbort);
      resolve();
    }, ms);
    const onAbort = () => {
      clearTimeout(timer);
      reject(new Error("Workflow wait aborted"));
    };
    signal?.addEventListener("abort", onAbort, { once: true });
  });

export const workflowListExpertsTool = {
  name: "workflow_list_experts",
  description:
    "List available native research experts in the current workspace and check whether the active workflow engine (LangGraph or EvoFlow) is ready before composing a workflow.",
  input: {
    type: "object",
    properties: {},
    additionalProperties: false,
  },
} as const;

export const workflowListCapabilitiesTool = {
  name: "workflow_list_capabilities",
  description:
    "Discover installed workflow capabilities in the active workspace: experts, MCP servers/tools, loaded skills, supported deterministic/AI node kinds, and active engine readiness.",
  input: {
    type: "object",
    properties: {},
    additionalProperties: false,
  },
} as const;

export const workflowValidateTool = {
  name: "workflow_validate",
  description:
    "Validate a composed v1/v2 workflow definition (topology, node fields, variable references, expert bindings, and active scheduler graph compilation) without saving or running it.",
  input: {
    type: "object",
    properties: {
      title: { type: "string", minLength: 1 },
      goal: { type: "string", minLength: 1 },
      schemaVersion: { type: "integer", enum: [1, 2] },
      inputsSchema: { type: "array", items: { type: "object" } },
      defaultInputs: { type: "object" },
      nodes: { type: "array", minItems: 1, items: { type: "object" } },
      limits: { type: "object" },
    },
    required: ["title", "goal", "nodes"],
    additionalProperties: false,
  },
} as const;

export const workflowSaveTool = {
  name: "workflow_save",
  description:
    "Save a validated workflow definition to the project workflow library after explicit user approval.",
  input: {
    type: "object",
    properties: {
      id: { type: "string" },
      expectedVersion: { type: "integer", minimum: 1 },
      title: { type: "string", minLength: 1 },
      goal: { type: "string", minLength: 1 },
      schemaVersion: { type: "integer", enum: [1, 2] },
      inputsSchema: { type: "array", items: { type: "object" } },
      defaultInputs: { type: "object" },
      nodes: { type: "array", minItems: 1, items: { type: "object" } },
      limits: { type: "object" },
    },
    required: ["title", "goal", "nodes"],
    additionalProperties: false,
  },
} as const;

export const workflowRunTool = {
  name: "workflow_run",
  description:
    "Assemble a hybrid DAG workflow (deterministic code/tool/http/template/if_else/loop/human_gate/subworkflow + llm/agent nodes) and run it on the active MatScope workflow engine. Asks user permission before starting, enforces host artifact receipts, and returns verified node outputs and handoffs.",
  input: {
    type: "object",
    properties: {
      schemaVersion: { type: "integer", enum: [1, 2] },
      title: { type: "string", minLength: 1, description: "Short workflow title." },
      goal: { type: "string", minLength: 1, description: "Overall scientific objective of the workflow." },
      inputsSchema: { type: "array", items: { type: "object" } },
      defaultInputs: { type: "object" },
      inputs: { type: "object", description: "Runtime parameter values for {{#inputs.<key>#}}." },
      nodes: {
        type: "array",
        minItems: 1,
        description: "Workflow nodes (agent, llm, code, tool, http, template, if_else, loop, human_gate, subworkflow).",
        items: {
          type: "object",
          properties: {
            kind: {
              type: "string",
              enum: ["agent", "llm", "code", "tool", "http", "template", "if_else", "loop", "human_gate", "subworkflow"],
            },
            id: { type: "string", minLength: 1 },
            dependsOn: { type: "array", items: { type: "string" } },
            when: { type: ["object", "null"] },
            expertId: { type: "string" },
            goal: { type: "string" },
            skills: { type: "array", items: { type: "string" } },
            viewpoint: { type: ["string", "null"] },
            inputs: { type: "array", items: { type: "object" } },
            outputArtifacts: { type: "array", items: { type: "string" } },
            requireEvidence: { type: "boolean" },
            systemPrompt: { type: ["string", "null"] },
            userPrompt: { type: "string" },
            language: { type: "string", enum: ["python", "r", "shell"] },
            script: { type: ["string", "null"] },
            scriptPath: { type: ["string", "null"] },
            serverId: { type: "string" },
            toolName: { type: "string" },
            arguments: { type: "object" },
            method: { type: "string", enum: ["GET", "POST", "PUT", "PATCH", "DELETE"] },
            url: { type: "string" },
            template: { type: "string", enum: ["join", "jinja", "json_extract"] },
            joinMode: { type: "string", enum: ["all", "any_settled"] },
            source: { type: ["string", "null"] },
            branches: { type: "array", items: { type: "object" } },
            defaultBranchId: { type: "string" },
            mode: { type: "string", enum: ["for_each", "while"] },
            itemsExpr: { type: ["string", "null"] },
            conditionExpr: { type: ["string", "null"] },
            maxIterations: { type: "integer", minimum: 1, maximum: 20 },
            bodyNodes: { type: "array", items: { type: "object" } },
            prompt: { type: "string" },
            reviewArtifacts: { type: "array", items: { type: "string" } },
            formFields: { type: "array", items: { type: "object" } },
            workflowId: { type: "string" },
            scope: { type: "string", enum: ["project", "builtin"] },
            inputMapping: { type: "object" },
            onError: { type: "string", enum: ["fail", "continue"] },
            retryPolicy: { type: "object" },
          },
          required: ["id"],
        },
      },
      limits: {
        type: "object",
        properties: {
          maxParallelNodes: { type: "integer", minimum: 1, maximum: 8 },
          maxNodes: { type: "integer", minimum: 1, maximum: 64 },
          maxAttempts: { type: "integer", minimum: 1, maximum: 5 },
          maxAssignments: { type: "integer", minimum: 1, maximum: 1000 },
        },
        additionalProperties: false,
      },
      wait: { type: "boolean", description: "Whether to wait for completion (default true)." },
      waitForApproval: { type: "boolean", description: "Wait even when awaiting host/human approval (default false)." },
      timeoutSeconds: { type: "integer", minimum: 10, maximum: 3600 },
    },
    required: ["title", "goal", "nodes"],
    additionalProperties: false,
  },
} as const;

export const workflowPatchNodeTool = {
  name: "workflow_patch_node",
  description:
    "Incrementally upsert or remove nodes in a workflow definition (and optionally validate on the host) without rewriting unaffected nodes.",
  input: {
    type: "object",
    properties: {
      definition: { type: "object", description: "Base workflow definition to patch." },
      upsertNodes: { type: "array", items: { type: "object" }, description: "Nodes to add or replace by id." },
      removeNodeIds: { type: "array", items: { type: "string" }, description: "Node IDs to delete (cascades dependsOn/when references)." },
      validate: { type: "boolean", description: "Run host validation after patching (default true)." },
    },
    required: ["definition"],
    additionalProperties: false,
  },
} as const;

export const workflowControlTool = {
  name: "workflow_control",
  description:
    "Pause, resume, or retry a failed/blocked node on an existing workflow run (gated by host permission; approvals remain interactive in UI).",
  input: {
    type: "object",
    properties: {
      runId: { type: "string", minLength: 1 },
      action: { type: "string", enum: ["pause", "resume", "retry"] },
      nodeId: { type: "string", description: "Required when action is retry." },
    },
    required: ["runId", "action"],
    additionalProperties: false,
  },
} as const;

export const workflowInspectTool = {
  name: "workflow_inspect",
  description: "Inspect the live snapshot, node handoffs, structured outputs, artifact receipts, and recent host events of a workflow run.",
  input: {
    type: "object",
    properties: {
      runId: { type: "string", minLength: 1 },
    },
    required: ["runId"],
    additionalProperties: false,
  },
} as const;

export async function listWorkflowExperts(workspace: string, sessionId: string): Promise<string> {
  const [expertsResult, engineStatus] = await Promise.all([
    workflowGatewayRequest<{ experts: unknown[] }>("experts", {}, workspace, sessionId),
    workflowGatewayRequest<Record<string, unknown>>("engineStatus", {}, workspace, sessionId),
  ]);
  return JSON.stringify(
    {
      defaultEngine: engineStatus.defaultEngine ?? engineStatus.engine,
      ready: Boolean(engineStatus.ready),
      error: engineStatus.error ?? null,
      experts: expertsResult.experts ?? [],
    },
    null,
    2,
  );
}

export async function listWorkflowCapabilities(workspace: string, sessionId: string): Promise<string> {
  const capabilities = await workflowGatewayRequest<Record<string, unknown>>(
    "capabilities",
    {},
    workspace,
    sessionId,
  );
  return JSON.stringify(capabilities, null, 2);
}

export async function validateComposedWorkflow(
  workspace: string,
  sessionId: string,
  input: ComposeWorkflowInput,
): Promise<string> {
  const definition = normalizeWorkflowDefinition(input);
  const result = await workflowGatewayRequest<Record<string, unknown>>(
    "validate",
    { definition },
    workspace,
    sessionId,
  );
  return JSON.stringify(result, null, 2);
}

export async function saveComposedWorkflow(
  ctx: { permission: { assert: (req: any) => Promise<void> } },
  context: { sessionID: string; agent: string; messageID: string; id: string },
  workspace: string,
  input: ComposeWorkflowInput & { id?: string; expectedVersion?: number },
): Promise<string> {
  const definition = normalizeWorkflowDefinition(input);
  await ctx.permission.assert({
    sessionID: context.sessionID,
    agent: context.agent,
    source: { type: "tool", messageID: context.messageID, id: context.id },
    action: "workflow_save",
    resources: [definition.title],
    save: [],
  });
  const saved = await workflowGatewayRequest<Record<string, unknown>>(
    "save",
    {
      ...(input.id ? { id: input.id } : {}),
      ...(input.expectedVersion ? { expectedVersion: input.expectedVersion } : {}),
      scope: "project",
      definition,
    },
    workspace,
    context.sessionID,
  );
  return JSON.stringify(saved, null, 2);
}

function describeNodeResource(node: Record<string, any>): string {
  switch (node.kind) {
    case "agent":
      return `${node.id}:${node.expertId}`;
    case "code":
      return `${node.id}:code(${node.language})`;
    case "http":
      return `${node.id}:http(${node.method} ${node.url})`;
    case "tool":
      return `${node.id}:tool(${node.serverId}/${node.toolName})`;
    default:
      return `${node.id}:${node.kind}`;
  }
}

export async function runComposedWorkflow(
  ctx: { permission: { assert: (req: any) => Promise<void> } },
  context: { sessionID: string; agent: string; messageID: string; id: string; signal?: AbortSignal },
  workspace: string,
  input: ComposeWorkflowInput,
): Promise<string> {
  const definition = normalizeWorkflowDefinition(input);
  const resources = [
    definition.title,
    ...definition.nodes.map(describeNodeResource),
  ];

  await ctx.permission.assert({
    sessionID: context.sessionID,
    agent: context.agent,
    source: { type: "tool", messageID: context.messageID, id: context.id },
    action: "workflow_run",
    resources,
    save: [],
  });

  const requestId = `agent-${randomUUID()}`;
  let snapshot = await workflowGatewayRequest<Record<string, any>>(
    "startTemporary",
    input.inputs ? { definition, requestId, inputs: input.inputs } : { definition, requestId },
    workspace,
    context.sessionID,
  );

  if (input.wait === false) {
    return JSON.stringify(summarizeSnapshot(snapshot), null, 2);
  }

  const timeoutMs = clampInt(input.timeoutSeconds, 600, 10, 3600) * 1000;
  const deadline = Date.now() + timeoutMs;

  while (!TERMINAL_RUN_STATUSES.has(snapshot.status)) {
    const nodes = Array.isArray(snapshot.nodes) ? snapshot.nodes : [];
    const awaiting = nodes.filter((n: Record<string, any>) => n.status === "awaiting_approval");
    const activeNonWaiting = nodes.some((n: Record<string, any>) =>
      ["preparing", "dispatching", "running", "cancelling"].includes(String(n.status)),
    );
    if (!input.waitForApproval && awaiting.length > 0 && !activeNonWaiting) {
      return JSON.stringify(
        {
          awaitingApproval: true,
          message:
            "Workflow is waiting for approval. Follow approvalLocation to review the requests and use workflow_inspect to monitor completion.",
          pendingApprovals: awaiting.map((n: Record<string, any>) => ({
            nodeId: n.node?.id,
            kind: n.node?.kind,
            pendingApproval: n.attempts?.[n.attempts.length - 1]?.pendingApproval ?? null,
          })),
          ...summarizeSnapshot(snapshot),
        },
        null,
        2,
      );
    }
    if (Date.now() >= deadline) {
      return JSON.stringify(
        {
          timedOut: true,
          message: "Workflow is still running; use workflow_inspect to check progress.",
          ...summarizeSnapshot(snapshot),
        },
        null,
        2,
      );
    }
    try {
      await sleep(1500, context.signal);
    } catch {
      return JSON.stringify(
        {
          interrupted: true,
          message: "Stopped waiting for workflow run; inspect or cancel it in Workflows.",
          ...summarizeSnapshot(snapshot),
        },
        null,
        2,
      );
    }
    snapshot = await workflowGatewayRequest<Record<string, any>>(
      "inspect",
      { runId: snapshot.runId },
      workspace,
      context.sessionID,
    );
  }

  return JSON.stringify(summarizeSnapshot(snapshot), null, 2);
}

export async function inspectWorkflowRun(
  workspace: string,
  sessionId: string,
  runId: string,
): Promise<string> {
  const [snapshot, events] = await Promise.all([
    workflowGatewayRequest<Record<string, any>>("inspect", { runId }, workspace, sessionId),
    workflowGatewayRequest<Array<Record<string, any>>>(
      "events",
      { runId, afterSequence: 0 },
      workspace,
      sessionId,
    ),
  ]);
  return JSON.stringify(
    {
      ...summarizeSnapshot(snapshot),
      recentEvents: events.slice(-15),
    },
    null,
    2,
  );
}

export async function patchComposedWorkflow(
  workspace: string,
  sessionId: string,
  input: {
    definition: ComposeWorkflowInput;
    upsertNodes?: ComposeWorkflowNodeInput[];
    removeNodeIds?: string[];
    validate?: boolean;
  },
): Promise<string> {
  const removeSet = new Set((input.removeNodeIds ?? []).map(String));
  let nodes = (input.definition.nodes ?? [])
    .filter((n) => !removeSet.has(String(n.id)))
    .map((n) => ({
      ...n,
      ...(Array.isArray(n.dependsOn) ? { dependsOn: n.dependsOn.filter((d) => !removeSet.has(String(d))) } : {}),
      ...(n.when && removeSet.has(String(n.when.sourceNode)) ? { when: null } : {}),
    }));

  for (const patchNode of input.upsertNodes ?? []) {
    const idx = nodes.findIndex((n) => String(n.id) === String(patchNode.id));
    if (idx >= 0) {
      nodes[idx] = patchNode;
    } else {
      nodes = [...nodes, patchNode];
    }
  }

  const patched = normalizeWorkflowDefinition({ ...input.definition, nodes });
  if (input.validate === false) {
    return JSON.stringify({ definition: patched }, null, 2);
  }
  const validation = await workflowGatewayRequest<Record<string, unknown>>(
    "validate",
    { definition: patched },
    workspace,
    sessionId,
  );
  return JSON.stringify({ definition: patched, validation }, null, 2);
}

export async function controlWorkflowRun(
  ctx: { permission: { assert: (req: any) => Promise<void> } },
  context: { sessionID: string; agent: string; messageID: string; id: string },
  workspace: string,
  input: { runId: string; action: "pause" | "resume" | "retry"; nodeId?: string },
): Promise<string> {
  if (input.action === "retry" && !input.nodeId?.trim()) {
    throw new Error("nodeId is required when action is retry");
  }
  await ctx.permission.assert({
    sessionID: context.sessionID,
    agent: context.agent,
    source: { type: "tool", messageID: context.messageID, id: context.id },
    action: "workflow_control",
    resources: [input.nodeId ? `${input.runId}:${input.action}:${input.nodeId}` : `${input.runId}:${input.action}`],
    save: [],
  });
  const command =
    input.action === "retry"
      ? { kind: "retry", nodeId: input.nodeId }
      : { kind: input.action };
  const snapshot = await workflowGatewayRequest<Record<string, any>>(
    "control",
    { runId: input.runId, command },
    workspace,
    context.sessionID,
  );
  return JSON.stringify(summarizeSnapshot(snapshot), null, 2);
}
