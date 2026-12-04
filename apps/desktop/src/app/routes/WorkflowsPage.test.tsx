import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ProviderInfo, SavedWorkflow, WorkflowExpert } from "@ai4s/sdk";
import { WorkflowClient, parseWorkflowDefinition, type WorkflowDefinition, type WorkflowSnapshot } from "../../../../../packages/sdk/src/workflow";
import i18n from "@/i18n";
import { WORKFLOW_TEMPLATES } from "@/lib/workflowTemplates";
import { WorkflowsPage } from "./WorkflowsPage";

const holder = vi.hoisted<{ client: WorkflowClient | null }>(() => ({ client: null }));
const native = vi.hoisted(() => ({ listPermissions: vi.fn(), replyPermission: vi.fn() }));
const runtimeState = vi.hoisted(() => ({ workspace: "/workspace" as string | null, projects: [], providers: Array<ProviderInfo>() }));
const loadedExperts = vi.hoisted(() => ({ values: [{ id: "research", description: "Research expert", model: null, mode: "subagent" }] as WorkflowExpert[] }));
vi.mock("@/lib/workflow", () => ({ getWorkflowClient: () => holder.client }));
vi.mock("@/lib/runtime", () => ({ useRuntimeStore: <T,>(selector: (state: typeof runtimeState) => T): T => selector(runtimeState), getClient: () => native }));
vi.mock("@/lib/webMode", () => ({ isGatewayWeb: false, signedInAccount: () => null }));

const emptyDefinition: WorkflowDefinition = { schemaVersion: 1, title: "Evidence review", goal: "Compare results", nodes: [], limits: { maxParallelNodes: 2, maxNodes: 12, maxAttempts: 2, maxAssignments: 24 } };
const researchDefinition: WorkflowDefinition = { ...emptyDefinition, nodes: [{ kind: "agent", id: "research-1", expertId: "research", goal: "Inspect data", model: { kind: "inherit-expert" }, dependsOn: [], inputs: [], viewpoint: null, outputContract: { artifacts: [], requireEvidence: false } }] };
function snapshot(definition: WorkflowDefinition): WorkflowSnapshot {
  return { schemaVersion: 1, engine: "evoflow", sourceRevision: "pinned-test-source", runId: "run-1", revisionId: "execution-1", parentRunId: null, title: definition.title, goal: definition.goal, status: "paused", control: "paused", limits: definition.limits, assignmentsStarted: 0, sequence: 1, createdAt: 1, updatedAt: 1, nodes: definition.nodes.map((node) => ({ node, status: "queued", binding: null, attempts: [], error: null, reusedFrom: null })) };
}
function inputObject(value: unknown): Record<string, unknown> {
  if (typeof value !== "object" || value === null || Array.isArray(value)) throw new Error("Invalid test input");
  return Object.fromEntries(Object.entries(value));
}
function setup(options: { runs?: WorkflowSnapshot[]; project?: SavedWorkflow[]; builtin?: SavedWorkflow[]; ready?: boolean; installing?: boolean; failFirstStart?: boolean; defaultEngine?: "langgraph" | "evoflow"; generate?: (goal: string) => Promise<WorkflowDefinition> } = {}) {
  let project = options.project ?? [];
  let builtin = options.builtin ?? [];
  let runs = options.runs ?? [];
  let defaultEngine: "langgraph" | "evoflow" = options.defaultEngine ?? "evoflow";
  const readyState: Record<"langgraph" | "evoflow", boolean> = {
    langgraph: options.ready ?? true,
    evoflow: options.ready ?? true,
  };
  let starts = 0;
  const admitted = new Map<string, WorkflowSnapshot>();
  const definitions = new Map<string, WorkflowDefinition>();
  const driverStatus = (engine: "langgraph" | "evoflow") => {
    const ready = readyState[engine];
    return {
      schemaVersion: 1,
      engine,
      sourceRevision: engine === "langgraph" ? "1.1.10" : "pinned-test-source",
      ready,
      error: ready || options.installing ? null : "Complete SDK not installed",
      installationState: ready ? "ready" : options.installing ? "installing" : "not_installed",
      installationPhase: ready ? "ready" : options.installing ? "downloadingSource" : "unavailable",
      wholeSdkImport: ready,
      ...(options.installing && engine === "evoflow" ? { downloadedBytes: 20_384_366, totalBytes: 203_843_669 } : {}),
    };
  };
  const status = () => ({
    ...driverStatus(defaultEngine),
    defaultEngine,
    engines: {
      langgraph: driverStatus("langgraph"),
      evoflow: driverStatus("evoflow"),
    },
  });
  const request = vi.fn(async (operation: string, input: unknown): Promise<unknown> => {
    const data = inputObject(input);
    switch (operation) {
      case "list": return { schemaVersion: 1, drafts: [], runs };
      case "library": return { project, builtin };
      case "beginThermalResearch": return { sessionId: "thermal-primary" };
      case "restartThermalResearch": {
        const original = runs.find((item) => item.runId === data.runId);
        if (!original?.thermalCompletion || typeof data.requestId !== "string") throw new Error("Invalid thermal rerun");
        const fresh = { ...snapshot(researchDefinition), runId: "thermal-rerun", status: "running", control: "running",
          thermalCompletion: original.thermalCompletion } as const;
        runs = [...runs, fresh];
        return fresh;
      }
      case "experts": return { experts: loadedExperts.values };
      case "engineStatus": return status();
      case "installEngine": {
        const target = data.engine === "langgraph" || data.engine === "evoflow" ? data.engine : defaultEngine;
        readyState[target] = true;
        return status();
      }
      case "setDefaultEngine": {
        if (data.engine !== "langgraph" && data.engine !== "evoflow") throw new Error("Unsupported engine");
        defaultEngine = data.engine;
        return status();
      }
      case "generate": {
        if (typeof data.goal !== "string" || !options.generate) throw new Error("Generation unavailable");
        return options.generate(data.goal);
      }
      case "save": {
        const definition = parseWorkflowDefinition(data.definition);
        const scope = data.scope === "builtin" ? "builtin" : "project";
        const list = scope === "builtin" ? builtin : project;
        const id = typeof data.id === "string" ? data.id : `saved-${list.length + 1}`;
        const previous = list.find((item) => item.id === id);
        if (previous && data.expectedVersion !== previous.version) throw new Error("Saved workflow changed");
        const saved: SavedWorkflow = { id, scope, version: (previous?.version ?? 0) + 1, definition, updatedAt: 1 };
        if (scope === "builtin") builtin = [...builtin.filter((item) => item.id !== id), saved];
        else project = [...project.filter((item) => item.id !== id), saved];
        return saved;
      }
      case "promote": {
        const saved = project.find((item) => item.id === data.id);
        if (!saved || saved.version !== data.expectedVersion) throw new Error("Invalid promotion binding");
        const promoted: SavedWorkflow = { ...saved, id: `builtin-${saved.id}`, scope: "builtin" };
        builtin = [...builtin, promoted]; return promoted;
      }
      case "startTemporary": {
        if (!readyState[defaultEngine] || typeof data.requestId !== "string") throw new Error("Engine unavailable");
        starts += 1;
        const definition = parseWorkflowDefinition(data.definition);
        const result = admitted.get(data.requestId) ?? { ...snapshot(definition), engine: defaultEngine, runId: `run-${admitted.size + 1}` };
        if (!admitted.has(data.requestId)) { runs = [...runs, result]; admitted.set(data.requestId, result); definitions.set(result.runId, definition); }
        if (options.failFirstStart && starts === 1) throw new Error("Response interrupted");
        return result;
      }
      case "export": {
        const run = runs.find((item) => item.runId === data.runId);
        if (!run) throw new Error("Missing source run");
        return { schemaVersion: 1, engine: "evoflow", exportedAt: 1, snapshot: run, revision: { id: run.revisionId, draftId: "execution-source", draftRevision: 1, definition: definitions.get(run.runId) ?? { schemaVersion: 1, title: run.title, goal: run.goal, nodes: run.nodes.map((item) => item.node), limits: run.limits }, publishedAt: 1 }, events: [] };
      }
      case "control": {
        const command = inputObject(data.command);
        const run = runs.find((item) => item.runId === data.runId);
        if (!run) throw new Error("Missing run");
        if (command.kind === "retry") { run.nodes[0].status = "queued"; run.status = "paused"; }
        else if (command.kind === "resume") { run.status = "running"; run.control = "running"; }
        else if (command.kind === "acknowledgeInterruption") { run.nodes[0].status = "interrupted"; run.status = "paused"; }
        else throw new Error("Unexpected control command");
        runs = [...runs]; return run;
      }
      case "events": return [];
      case "capabilities":
        return {
          schemaVersion: 1,
          engineStatus: status(),
          experts: loadedExperts.values,
          nodeKinds: [],
          mcpServers: [{ id: "matscope", name: "matscope", tools: ["list_files", "read_text_file"] }],
          skills: [{ name: "nature-reader", description: "Read papers" }],
        };
      case "validate":
        return { valid: true, errors: [], warnings: [] };
      case "testNode":
        return { status: "complete", nodeId: String(data.nodeId ?? "step-1"), outputs: { ok: true } };
      default: throw new Error(`Unexpected test operation ${operation}`);
    }
  });
  holder.client = new WorkflowClient({ request });
  render(<MemoryRouter><WorkflowsPage /></MemoryRouter>);
  return { request };
}
async function editBuiltin(user: ReturnType<typeof userEvent.setup>, title = "Literature review") {
  const table = await screen.findByRole("table", { name: "Built-in workflows" });
  const row = within(table).getByRole("row", { name: new RegExp(title) });
  await user.click(within(row).getByRole("button", { name: "Edit" }));
}
async function addManualNode(user: ReturnType<typeof userEvent.setup>, goal: string) {
  await user.click(screen.getByRole("button", { name: "Add expert" }));
  await user.type(screen.getByLabelText("Assignment goal"), goal);
}

beforeEach(async () => {
  await i18n.changeLanguage("en"); sessionStorage.clear(); native.listPermissions.mockReset(); native.replyPermission.mockReset(); runtimeState.providers = []; runtimeState.workspace = "/workspace";
  loadedExperts.values = [{ id: "research", description: "Research expert", model: null, mode: "subagent" }];
  vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
});

describe("temporary workflows, explicit library saves, and native run controls", () => {
  it("shows thermal data coverage without opening attempt details", async () => {
    const user = userEvent.setup();
    const run = snapshot({ ...emptyDefinition, nodes: [{
      kind: "tool", id: "data", serverId: "matscope", toolName: "thermal_research_data",
      arguments: {}, dependsOn: [], outputContract: { artifacts: [], requireEvidence: false },
    }, {
      kind: "agent", id: "data-review", expertId: "materials-data", goal: "Review database evidence",
      model: { kind: "inherit-expert" }, dependsOn: ["data"], inputs: [], viewpoint: null,
      outputContract: { artifacts: [], requireEvidence: false },
    }] });
    run.nodes[0].status = "complete";
    run.nodes[0].attempts = [{
      id: "attempt-1", index: 1, generation: 1, status: "complete", sessionId: null,
      createdAt: 1, updatedAt: 1, inputReceipts: [], handoff: null, artifacts: [],
      pendingApproval: null, error: null, outputs: {
        source_summary: {
          aflow: { attempted: 4, failed: 0, skipped: 0, zero_hits: 1, incomplete: 1 },
          oqmd: { attempted: 2, failed: 2, skipped: 2, reason: "server_error", http_status: 502,
            skipped_reasons: { source_unavailable: 2 } },
          mc3d: { attempted: 1, failed: 0, skipped: 0, records: 5, structures: 5,
            url: "https://optimade.materialscloud.org/main/mc3d-pbesol-v2/v1/structures/fixture" },
        },
        phase_coverage: { "Ag-Se": "truncated" },
      },
    }];
    run.nodes[1].status = "failed";
    run.nodes[1].error = "Quota or rate limit reached. Check provider usage and retry later.";
    run.nodes[1].binding = {
      expertId: "materials-data", modelId: "fixture/review-model", variant: null,
      configurationFingerprint: "fixture", profileRevision: "fixture", runtimeVersion: "fixture",
    };
    setup({ runs: [run] });
    await user.click(await screen.findByRole("button", { name: "Evidence review Paused" }));
    expect(screen.getByRole("heading", { name: "Material database coverage" })).toBeVisible();
    expect(screen.getByText("4 checked · 0 failed · 0 skipped")).toBeVisible();
    expect(screen.getByText("Queries with no matches (1)")).toBeVisible();
    expect(screen.getByText("Results with incomplete coverage (1)")).toBeVisible();
    expect(screen.getByText("Database service failed (HTTP 502)")).toBeVisible();
    expect(screen.getByText("Skipped after repeated failures (2)")).toBeVisible();
    expect(screen.getByText("5 matching records · 5 usable structures")).toBeVisible();
    expect(screen.getByRole("link", { name: "Open Materials Cloud MC3D record" })).toHaveAttribute(
      "href", "https://optimade.materialscloud.org/main/mc3d-pbesol-v2/v1/structures/fixture");
    await user.click(screen.getByText("Materials Project competing phase coverage"));
    expect(screen.getByText("Ag-Se · Result limit reached")).toBeVisible();
    expect(screen.getByText("fixture/review-model")).toBeVisible();
    expect(screen.getByText("Quota or rate limit reached. Check provider usage and retry later.")).toBeVisible();
  });

  it("renders two actual workflow tables and opens a separate builder without automatically saving", async () => {
    const user = userEvent.setup(); const { request } = setup();
    expect(await screen.findByRole("table", { name: "Built-in workflows" })).toBeInTheDocument();
    expect(screen.getByRole("table", { name: "Custom workflows" })).toBeInTheDocument();
    expect(screen.queryByLabelText("Workflow name")).not.toBeInTheDocument();
    await editBuiltin(user);
    expect(screen.getByLabelText("Workflow name")).toHaveValue("Literature review");
    expect(screen.getByRole("region", { name: "DAG builder" })).toBeInTheDocument();
    expect(screen.queryByRole("table")).not.toBeInTheDocument();
    expect(request.mock.calls.some(([operation]) => ["save", "promote", "startTemporary", "createDraft", "publish"].includes(operation))).toBe(false);
  });

  it("keeps shipped definitions previewable without a project", async () => {
    runtimeState.workspace = null; const { request } = setup();
    expect(await screen.findByRole("button", { name: "Preview Data analysis" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Load into editor" })).toBeDisabled();
    expect(request).not.toHaveBeenCalled();
  });

  it("generates an editable temporary DAG only after clicking and never writes the library or runs it", async () => {
    const user = userEvent.setup();
    let resolveGeneration: (definition: WorkflowDefinition) => void = () => { throw new Error("Generation has not started"); };
    const generated = { ...researchDefinition, title: "Generated evidence review" };
    const { request } = setup({ ready: false, generate: () => new Promise((resolve) => { resolveGeneration = resolve; }) });
    await editBuiltin(user);
    expect(screen.getByRole("button", { name: "Generate temporary workflow" })).toBeDisabled();
    await user.type(screen.getByLabelText("Describe the workflow to generate"), "  Compare two evidence perspectives  ");
    expect(request.mock.calls.some(([operation]) => operation === "generate")).toBe(false);
    expect(screen.getByText(/current OpenCode default model/)).toHaveTextContent("may use your provider quota");
    await user.click(screen.getByRole("button", { name: "Generate temporary workflow" }));
    expect(screen.getByRole("button", { name: "Generating workflow…" })).toBeDisabled();
    expect(screen.getByLabelText("Workflow name")).toBeDisabled();
    expect(screen.getByRole("button", { name: "Add expert" })).toBeDisabled();
    resolveGeneration(generated);
    await screen.findByText("Generated workflow is temporary. Review and edit the canvas, then save or run explicitly.");
    expect(screen.getByLabelText("Workflow name")).toHaveValue("Generated evidence review");
    expect(screen.getByLabelText("Native expert")).toHaveValue("research");
    expect(screen.queryByRole("button", { name: "Save built-in workflow" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Save to project" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Run current workflow" })).toBeDisabled();
    expect(request.mock.calls.find(([operation]) => operation === "generate")?.[1]).toEqual({ goal: "Compare two evidence perspectives" });
    expect(request.mock.calls.some(([operation]) => ["save", "promote", "startTemporary", "publish"].includes(operation))).toBe(false);
    await user.click(screen.getByRole("button", { name: "Back to library" }));
    expect(within(screen.getByRole("table", { name: "Custom workflows" })).getByText("No custom workflows saved in this project.")).toBeInTheDocument();
  });

  it("keeps the current edited graph and saved scope intact when natural-language generation fails", async () => {
    const user = userEvent.setup();
    const { request } = setup({ generate: async () => { throw new Error("Configured model unavailable"); } });
    await editBuiltin(user);
    await user.clear(screen.getByLabelText("Workflow name")); await user.type(screen.getByLabelText("Workflow name"), "Keep this edited review");
    await user.clear(screen.getByLabelText("Assignment goal")); await user.type(screen.getByLabelText("Assignment goal"), "Keep the original evidence assignment");
    await user.type(screen.getByLabelText("Describe the workflow to generate"), "Generate another workflow");
    await user.click(screen.getByRole("button", { name: "Generate temporary workflow" }));
    await waitFor(() => expect(screen.getAllByRole("alert").some((alert) => alert.textContent?.includes("Configured model unavailable"))).toBe(true));
    expect(screen.getByLabelText("Workflow name")).toHaveValue("Keep this edited review");
    expect(screen.getByLabelText("Assignment goal")).toHaveValue("Keep the original evidence assignment");
    expect(screen.getByLabelText("Select node to edit")).toHaveValue("review.support");
    expect(screen.getByRole("button", { name: "Save built-in workflow" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Generate temporary workflow" })).toBeEnabled();
    expect(request.mock.calls.some(([operation]) => ["save", "promote", "startTemporary", "publish"].includes(operation))).toBe(false);
  });

  it("sends a thermal research goal to the originating primary session before admission", async () => {
    const user = userEvent.setup();
    const { request } = setup();
    await user.type(screen.getByLabelText("Thermal conductivity research goal"), "Find new SiC phases");
    await user.click(screen.getByRole("button", { name: "Start thermal materials research" }));
    await waitFor(() => expect(request).toHaveBeenCalledWith("beginThermalResearch", { goal: "Find new SiC phases" }, undefined));
    expect(request.mock.calls.some(([operation]) => operation === "startTemporary")).toBe(false);
  });

  it("starts a new thermal run from a failed run through the dedicated host operation", async () => {
    const user = userEvent.setup();
    const original = snapshot(researchDefinition);
    original.status = "failed";
    original.thermalCompletion = { sessionId: "thermal-primary", primaryAgent: "build", delivered: true };
    const { request } = setup({ runs: [original] });
    await user.click(await screen.findByRole("button", { name: "Evidence review Failed" }));
    await user.click(screen.getByRole("button", { name: "Run again from scratch" }));
    expect(await screen.findByText("thermal-rerun")).toBeVisible();
    expect(request).toHaveBeenCalledWith("restartThermalResearch", {
      runId: original.runId, requestId: expect.stringMatching(/^[0-9a-f]{32}$/),
    }, undefined);
    expect(request.mock.calls.some(([operation]) => ["export", "startTemporary", "fork"].includes(operation))).toBe(false);
  });

  it("runs a temporary workflow directly and never adds it to the saved library", async () => {
    const user = userEvent.setup(); const { request } = setup();
    await user.click(await screen.findByRole("button", { name: "New workflow" }));
    await user.type(screen.getByLabelText("Workflow name"), "Temporary analysis");
    await user.type(screen.getByLabelText("Research goal"), "Compare evidence");
    await addManualNode(user, "Inspect the actual data");
    await user.click(screen.getByRole("button", { name: "Run current workflow" }));
    await screen.findByText("Host events");
    expect(screen.getByText("Execution engine: evoflow")).toBeInTheDocument();
    expect(request.mock.calls.filter(([operation]) => operation === "startTemporary")).toHaveLength(1);
    expect(request.mock.calls.some(([operation]) => ["save", "createDraft", "publish", "start"].includes(operation))).toBe(false);
    await user.click(screen.getByRole("button", { name: "Back to library" }));
    expect(within(screen.getByRole("table", { name: "Custom workflows" })).getByText("No custom workflows saved in this project.")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Continue temporary workflow" }));
    expect(screen.getByLabelText("Workflow name")).toHaveValue("Temporary analysis");
  });

  it("saves explicitly and promotes the saved version for global reuse", async () => {
    const user = userEvent.setup(); const { request } = setup();
    await user.click(await screen.findByRole("button", { name: "New workflow" }));
    await user.type(screen.getByLabelText("Workflow name"), "Reusable analysis"); await user.type(screen.getByLabelText("Research goal"), "Compare evidence"); await addManualNode(user, "Inspect data");
    await user.click(screen.getByRole("button", { name: "Save to project" })); await screen.findByText("Workflow saved.");
    await user.click(screen.getByRole("button", { name: "Back to library" }));
    const custom = screen.getByRole("table", { name: "Custom workflows" });
    await user.click(within(custom).getByRole("button", { name: "Promote to built-in" }));
    await screen.findByText("Project workflow promoted to the built-in library.");
    expect(request.mock.calls.find(([operation]) => operation === "promote")?.[1]).toEqual({ id: "saved-1", expectedVersion: 1 });
    expect(within(screen.getByRole("table", { name: "Built-in workflows" })).getByText("Reusable analysis")).toBeInTheDocument();
    expect(within(custom).getByText("Reusable analysis")).toBeInTheDocument();
  });

  it("edits an included built-in and saves its override without duplicating the library row", async () => {
    const user = userEvent.setup(); const { request } = setup({ ready: false });
    await editBuiltin(user); await user.clear(screen.getByLabelText("Workflow name")); await user.type(screen.getByLabelText("Workflow name"), "Updated review");
    await user.click(screen.getByRole("button", { name: "Save built-in workflow" })); await screen.findByText("Built-in workflow updated and available to other projects.");
    expect(request.mock.calls.find(([operation]) => operation === "save")?.[1]).toMatchObject({ id: "literatureReview", scope: "builtin", definition: { title: "Updated review" } });
    await user.click(screen.getByRole("button", { name: "Back to library" }));
    const table = screen.getByRole("table", { name: "Built-in workflows" }); expect(within(table).getAllByRole("row")).toHaveLength(5); expect(within(table).getByText("Updated review")).toBeInTheDocument();
  });

  it("allows saving with unresolved experts while requiring exact loaded experts for execution", async () => {
    const user = userEvent.setup(); const { request } = setup(); await editBuiltin(user, "Reproducible data analysis");
    expect(screen.getByRole("alert")).toHaveTextContent("data-analyst"); expect(screen.getByRole("button", { name: "Save to project" })).toBeEnabled(); expect(screen.getByRole("button", { name: "Run current workflow" })).toBeDisabled();
    for (const node of WORKFLOW_TEMPLATES[1].definition.nodes.filter((node) => node.kind === "agent")) { await user.selectOptions(screen.getByLabelText("Select node to edit"), node.id); await user.selectOptions(screen.getByLabelText("Native expert"), "research"); }
    expect(screen.getByRole("button", { name: "Run current workflow" })).toBeEnabled(); expect(request.mock.calls.some(([operation]) => operation === "startTemporary")).toBe(false);
  });

  it("keeps edit and save available without EvoFlow and installs only after the concrete confirmation", async () => {
    const user = userEvent.setup(); const { request } = setup({ ready: false }); await editBuiltin(user);
    expect(screen.getByRole("button", { name: "Run current workflow" })).toBeDisabled(); expect(screen.getByRole("button", { name: "Save to project" })).toBeEnabled();
    await user.click(screen.getByRole("button", { name: "Install EvoFlow SDK" }));
    const confirmation = screen.getByRole("alertdialog", { name: "Install the complete EvoFlow SDK?" }); expect(confirmation).toHaveTextContent("203 MB"); expect(confirmation).toHaveTextContent("PolyForm Noncommercial"); expect(confirmation).toHaveTextContent("pinned-test-source");
    expect(request.mock.calls.some(([operation]) => operation === "installEngine")).toBe(false);
    await user.click(within(confirmation).getByRole("button", { name: "Cancel" })); expect(request.mock.calls.some(([operation]) => operation === "installEngine")).toBe(false);
    await user.click(screen.getByRole("button", { name: "Install EvoFlow SDK" })); await user.click(screen.getByRole("button", { name: "Download and install" }));
    await screen.findByText("Ready"); expect(request.mock.calls.filter(([operation]) => operation === "installEngine")).toHaveLength(1);
  });

  it("displays actual installation download progress and keeps execution disabled until the SDK is ready", async () => {
    const user = userEvent.setup(); const { request } = setup({ ready: false, installing: true });
    await screen.findByText("Installing");
    expect(screen.getByText("Installation phase: Downloading source")).toBeInTheDocument();
    const progress = screen.getByRole("progressbar", { name: "EvoFlow source download" });
    expect(progress).toHaveAttribute("value", "20384366"); expect(progress).toHaveAttribute("max", "203843669");
    expect(screen.getByRole("button", { name: "Install EvoFlow SDK" })).toBeDisabled();
    await editBuiltin(user);
    expect(screen.getByRole("button", { name: "Run current workflow" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Save to project" })).toBeEnabled();
    expect(request.mock.calls.some(([operation]) => operation === "installEngine")).toBe(false);
  });

  it("assembles parallel expert nodes and Join manually and saves canvas positions", async () => {
    const user = userEvent.setup(); const { request } = setup(); await user.click(await screen.findByRole("button", { name: "New workflow" }));
    await user.type(screen.getByLabelText("Workflow name"), "Two perspectives"); await user.type(screen.getByLabelText("Research goal"), "Compare evidence"); await addManualNode(user, "Supporting evidence"); await addManualNode(user, "Contradictory evidence"); await user.click(screen.getByRole("button", { name: "Add join" })); await user.click(screen.getByRole("button", { name: "Save to project" })); await screen.findByText("Workflow saved.");
    const payload = inputObject(request.mock.calls.find(([operation]) => operation === "save")?.[1]); const definition = parseWorkflowDefinition(payload.definition);
    expect(definition.nodes.slice(0, 2).map((node) => node.dependsOn)).toEqual([[], []]); expect(definition.nodes[2]).toMatchObject({ kind: "template", template: "join", dependsOn: definition.nodes.slice(0, 2).map((node) => node.id) }); expect(Object.keys(definition.canvas?.positions ?? {})).toEqual(definition.nodes.map((node) => node.id));
  });

  it("inserts workflow modules twice as editable ordinary nodes with independent artifact paths", async () => {
    const user = userEvent.setup(); const { request } = setup(); await user.click(await screen.findByRole("button", { name: "New workflow" })); await user.selectOptions(screen.getByLabelText("Reusable workflow"), "builtin:dataAnalysis"); await user.click(screen.getByRole("button", { name: "Insert module" })); await user.click(screen.getByRole("button", { name: "Insert module" })); await user.click(screen.getByRole("button", { name: "Save to project" })); await screen.findByText("Workflow saved.");
    const payload = inputObject(request.mock.calls.find(([operation]) => operation === "save")?.[1]); const definition = parseWorkflowDefinition(payload.definition); expect(definition.nodes).toHaveLength(10); expect(new Set(definition.nodes.map((node) => node.id)).size).toBe(10); expect(definition.nodes[5].id).toBe("module-reproducible-data-analysis-2.analysis.audit"); expect(definition.nodes[5].dependsOn).toEqual([]);
  });

  it("reconciles a lost temporary-run response using the same definition and request identity", async () => {
    const user = userEvent.setup(); const { request } = setup({ project: [{ id: "saved", scope: "project", version: 1, updatedAt: 1, definition: researchDefinition }], failFirstStart: true }); const custom = await screen.findByRole("table", { name: "Custom workflows" }); await user.click(within(custom).getByRole("button", { name: "Run" })); await screen.findByText("Error: Response interrupted"); await user.click(screen.getByRole("button", { name: "Reconcile existing start request" })); await screen.findByText("Host events"); const starts = request.mock.calls.filter(([operation]) => operation === "startTemporary"); expect(starts).toHaveLength(2); expect(starts[0][1]).toEqual(starts[1][1]); expect(sessionStorage.getItem("ai4s.workflow-admission:/workspace")).toBeNull();
  });

  it("checks native approval session ownership before replying", async () => {
    const user = userEvent.setup(); const run = snapshot(researchDefinition); run.nodes[0].status = "awaiting_approval"; run.nodes[0].attempts = [{ id: "attempt-1", index: 1, generation: 1, status: "awaiting_approval", sessionId: "session-owned", createdAt: 1, updatedAt: 1, inputReceipts: [], handoff: null, artifacts: [], pendingApproval: { requestId: "request-1", action: "bash", resources: ["python analyze.py"] }, error: null }]; native.listPermissions.mockResolvedValue([{ requestId: "request-1", sessionId: "session-unrelated" }]); setup({ runs: [run] }); await user.click(await screen.findByRole("button", { name: "Evidence review Paused" })); await user.click(screen.getByRole("button", { name: "Allow once" })); await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent("This request is no longer open")); expect(native.replyPermission).not.toHaveBeenCalled(); expect(native.listPermissions).toHaveBeenCalledWith("session-owned");
  });

  it("loads historical runs into a temporary builder and preserves disabled model identities", async () => {
    const user = userEvent.setup(); runtimeState.providers = [{ id: "lab", name: "Lab", models: [{ id: "disabled", name: "Disabled model", userEnabled: false }, { id: "allowed", name: "Allowed model" }] }]; const source = snapshot({ ...researchDefinition, nodes: [{ ...researchDefinition.nodes[0], kind: "agent", id: "research-1", expertId: "research", goal: "Inspect data", model: { kind: "pinned", modelId: "lab/disabled", variant: null }, inputs: [], viewpoint: "Challenge assumptions", outputContract: { artifacts: [], requireEvidence: false } }] }); const { request } = setup({ runs: [source] }); await user.click(await screen.findByRole("button", { name: "Evidence review Paused" })); await user.click(screen.getByRole("button", { name: "Edit and run again" })); const select = screen.getByLabelText("Model"); expect(select).toHaveValue("lab/disabled"); expect(within(select).getByRole("option", { name: "lab/disabled (unavailable or disabled)" })).toBeDisabled(); await user.selectOptions(select, "lab/allowed"); await user.click(screen.getByRole("button", { name: "Run current workflow" })); await screen.findByText("Host events"); expect(inputObject(request.mock.calls.find(([operation]) => operation === "startTemporary")?.[1]).definition).toMatchObject({ nodes: [{ model: { kind: "pinned", modelId: "lab/allowed" }, viewpoint: "Challenge assumptions" }] }); expect(request.mock.calls.some(([operation]) => ["save", "publish", "fork"].includes(operation))).toBe(false);
  });

  it("queues retries separately from resuming paused execution", async () => {
    const user = userEvent.setup(); const source = snapshot(researchDefinition); source.nodes[0].status = "failed"; const { request } = setup({ runs: [source] }); await user.click(await screen.findByRole("button", { name: "Evidence review Paused" })); await user.click(screen.getByRole("button", { name: "Retry node" })); await screen.findAllByText("Queued"); expect(screen.getByText("Retry queues a new attempt. Resume the paused run to dispatch queued work.")).toBeInTheDocument(); await user.click(screen.getByRole("button", { name: "Resume" })); await screen.findByText("Running"); expect(request.mock.calls.filter(([operation]) => operation === "control").map(([, input]) => input)).toEqual([{ runId: "run-1", command: { kind: "retry", nodeId: "research-1" } }, { runId: "run-1", command: { kind: "resume" } }]);
  });

  it("blocks resume and edits while an attempt is uncertain and requires interruption confirmation", async () => {
    const user = userEvent.setup(); const source = snapshot(researchDefinition); source.status = "recovery_required"; source.nodes[0].status = "recovery_required"; const { request } = setup({ runs: [source] }); await user.click(await screen.findByRole("button", { name: "Evidence review Recovery required" })); expect(screen.getByRole("button", { name: "Resume" })).toBeDisabled(); expect(screen.getByRole("button", { name: "Edit and run again" })).toBeDisabled(); await user.click(screen.getByRole("button", { name: "Acknowledge interruption" })); expect(screen.getByRole("alertdialog")).toBeInTheDocument(); expect(request.mock.calls.some(([operation]) => operation === "control")).toBe(false);
  });

  it("switches the system default workflow engine and installs LangGraph after MIT confirmation", async () => {
    const user = userEvent.setup();
    const { request } = setup({ ready: false, defaultEngine: "evoflow" });
    const switcher = await screen.findByRole("group", { name: "Default workflow engine" });
    await user.click(within(switcher).getByRole("button", { name: "LangGraph" }));
    await screen.findByText("Default workflow engine switched to LangGraph.");
    expect(request).toHaveBeenCalledWith("setDefaultEngine", { engine: "langgraph" }, undefined);
    await user.click(screen.getByRole("button", { name: "Install LangGraph" }));
    const dialog = screen.getByRole("alertdialog", { name: "Install the LangGraph workflow runtime?" });
    expect(dialog).toHaveTextContent("MIT-licensed");
    await user.click(within(dialog).getByRole("button", { name: "Install LangGraph" }));
    await screen.findByText("Ready");
    expect(request).toHaveBeenCalledWith("installEngine", { engine: "langgraph" }, undefined);
  });

  it("filters built-in workflows by search query in the upgraded library", async () => {
    const user = userEvent.setup();
    setup();
    const table = await screen.findByRole("table", { name: "Built-in workflows" });
    expect(within(table).getByText("Literature review")).toBeInTheDocument();
    expect(within(table).getByText("Reproducible data analysis")).toBeInTheDocument();
    await user.type(screen.getByRole("searchbox", { name: "Filter workflows" }), "data analysis");
    expect(within(table).queryByText("Literature review")).not.toBeInTheDocument();
    expect(within(table).getByText("Reproducible data analysis")).toBeInTheDocument();
  });

  it("supports adding deterministic v2 nodes in the builder and submitting host human_gate approvals", async () => {
    const user = userEvent.setup();
    const replyHandler = vi.fn();
    const v2Run: WorkflowSnapshot = {
      schemaVersion: 1,
      engine: "langgraph",
      sourceRevision: "1.1.10",
      runId: "run-v2",
      revisionId: "rev-v2",
      parentRunId: null,
      title: "Gate review",
      goal: "Approve artifact",
      status: "running",
      control: "running",
      limits: emptyDefinition.limits,
      assignmentsStarted: 1,
      sequence: 2,
      createdAt: 1,
      updatedAt: 1,
      nodes: [
        {
          node: {
            kind: "human_gate",
            id: "gate-1",
            dependsOn: [],
            prompt: "Confirm report",
            reviewArtifacts: ["results/out.md"],
            formFields: [{ key: "reviewer", label: "Reviewer", fieldType: "string", required: true }],
          },
          status: "awaiting_approval",
          binding: null,
          attempts: [
            {
              id: "att-1",
              index: 1,
              generation: 1,
              status: "awaiting_approval",
              sessionId: null,
              createdAt: 1,
              updatedAt: 1,
              inputReceipts: [],
              handoff: null,
              artifacts: [],
              pendingApproval: {
                requestId: "req-gate-1",
                action: "workflow.human_gate",
                resources: ["results/out.md"],
                kind: "human_gate",
                prompt: "Confirm report",
                formFields: [{ key: "reviewer", label: "Reviewer", fieldType: "string", required: true }],
              },
              error: null,
            },
          ],
          error: null,
          reusedFrom: null,
        },
      ],
    };

    const { request } = setup({ runs: [v2Run] });
    // Override request spy for replyApproval
    const origImpl = request.getMockImplementation();
    request.mockImplementation(async (op, input) => {
      if (op === "replyApproval") {
        replyHandler(input);
        v2Run.nodes[0].status = "complete";
        v2Run.nodes[0].attempts[0].pendingApproval = null;
        return v2Run;
      }
      return origImpl ? origImpl(op, input) : undefined;
    });

    await user.click(await screen.findByRole("button", { name: "Gate review Running" }));
    await user.type(screen.getByLabelText("Reviewer *"), "alice");
    await user.click(screen.getByRole("button", { name: "Allow once" }));
    await waitFor(() => expect(replyHandler).toHaveBeenCalledWith({
      runId: "run-v2",
      nodeId: "gate-1",
      requestId: "req-gate-1",
      approved: true,
      payload: { reviewer: "alice" },
    }));

    // Verify deterministic Code node can be added in builder
    await user.click(screen.getByRole("button", { name: "Back to library" }));
    await user.click(screen.getByRole("button", { name: "New workflow" }));
    await user.click(screen.getByRole("button", { name: "Code" }));
    expect(screen.getByLabelText("Language")).toHaveValue("python");
  });

  it("prompts RunInputsModal for workflows with inputsSchema and sends Allow for this run leaseScope", async () => {
    const user = userEvent.setup();
    const startSpy = vi.fn();
    const replyHandler = vi.fn();
    const paramWorkflow: SavedWorkflow = {
      id: "param-1",
      scope: "project",
      version: 1,
      updatedAt: 1,
      definition: {
        schemaVersion: 2,
        title: "Parameterized run",
        goal: "Collect run inputs before dispatch",
        inputsSchema: [{ key: "topic", label: "Topic", fieldType: "string", required: true }],
        limits: emptyDefinition.limits,
        nodes: [
          {
            kind: "template",
            id: "tpl-1",
            dependsOn: [],
            template: "jinja",
            source: "Hello {{#inputs.topic#}}",
          },
        ],
      },
    };
    const permRun: WorkflowSnapshot = {
      schemaVersion: 1,
      engine: "langgraph",
      sourceRevision: "1.1.10",
      runId: "run-perm",
      revisionId: "rev-perm",
      parentRunId: null,
      title: "Code lease run",
      goal: "Grant per-run lease",
      status: "running",
      control: "running",
      limits: emptyDefinition.limits,
      assignmentsStarted: 1,
      sequence: 1,
      createdAt: 1,
      updatedAt: 1,
      nodes: [
        {
          node: { kind: "code", id: "py-1", dependsOn: [], language: "python", script: "print(1)" },
          status: "awaiting_approval",
          binding: null,
          attempts: [
            {
              id: "att-perm",
              index: 1,
              generation: 1,
              status: "awaiting_approval",
              sessionId: null,
              createdAt: 1,
              updatedAt: 1,
              inputReceipts: [],
              handoff: null,
              artifacts: [],
              pendingApproval: {
                requestId: "req-perm-1",
                action: "workflow.code",
                resources: ["python"],
                kind: "permission",
              },
              error: null,
            },
          ],
          error: null,
          reusedFrom: null,
        },
      ],
    };

    const { request } = setup({ project: [paramWorkflow], runs: [permRun] });
    const origImpl = request.getMockImplementation();
    request.mockImplementation(async (op, input) => {
      if (op === "startTemporary") {
        startSpy(input);
      }
      if (op === "replyApproval") {
        replyHandler(input);
        permRun.nodes[0].status = "complete";
        permRun.nodes[0].attempts[0].pendingApproval = null;
        return permRun;
      }
      return origImpl ? origImpl(op, input) : undefined;
    });

    await user.click(await screen.findByRole("button", { name: "Code lease run Running" }));
    await user.click(screen.getByRole("button", { name: "Allow for this run" }));
    await waitFor(() => expect(replyHandler).toHaveBeenCalledWith({
      runId: "run-perm",
      nodeId: "py-1",
      requestId: "req-perm-1",
      approved: true,
      payload: null,
      leaseScope: "run",
    }));

    await user.click(screen.getByRole("button", { name: "Back to library" }));
    const customTable = await screen.findByRole("table", { name: "Custom workflows" });
    const row = within(customTable).getByRole("row", { name: /Parameterized run/ });
    await user.click(within(row).getByRole("button", { name: "Edit" }));
    await user.click(screen.getByRole("button", { name: "Run current workflow" }));
    expect(await screen.findByRole("dialog", { name: "Workflow run inputs" })).toBeInTheDocument();
    await user.type(screen.getByLabelText("Topic *"), "Neurobiology");
    await user.click(screen.getByRole("button", { name: "Start workflow" }));
    await waitFor(() => expect(startSpy).toHaveBeenCalledWith(expect.objectContaining({
      inputs: { topic: "Neurobiology" },
    })));
  });
});
