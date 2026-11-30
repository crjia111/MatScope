import { describe, expect, it, vi } from "vitest";
import { WorkflowClient, parseWorkflowDefinition, type WorkflowDefinition } from "../../../../packages/sdk/src/workflow";

const definition: WorkflowDefinition = {
  schemaVersion: 1, title: "Compare evidence", goal: "Compare independent analyses",
  limits: { maxParallelNodes: 2, maxNodes: 12, maxAttempts: 2, maxAssignments: 24 },
  nodes: [
    { kind: "agent", id: "analysis", expertId: "research", goal: "Review evidence", model: { kind: "inherit-expert" }, dependsOn: [], inputs: [], viewpoint: "Skeptical", outputContract: { artifacts: [], requireEvidence: true } },
    { kind: "template", id: "join", dependsOn: ["analysis"], template: "join" },
  ],
};

describe("workflow host boundary", () => {
  it("preserves explicit model inheritance, evidence requirements and deterministic joins", async () => {
    const request = vi.fn(async () => ({ id: "draft-1", revision: 1, definition, updatedAt: 1 }));
    const client = new WorkflowClient({ request }, "/registered-workspace");
    expect(await client.createDraft(definition)).toEqual({ id: "draft-1", revision: 1, definition, updatedAt: 1 });
    expect(request).toHaveBeenCalledWith("createDraft", definition, "/registered-workspace");
  });

  it("rejects unsupported graph schemas and executable template kinds", () => {
    expect(() => parseWorkflowDefinition({ ...definition, schemaVersion: 99 })).toThrow("schema version");
    expect(() => parseWorkflowDefinition({ ...definition, nodes: [{ kind: "template", id: "x", dependsOn: [], template: "shell" }] })).toThrow("response state");
  });

  it("parses schemaVersion 2 hybrid deterministic nodes, branching, and host capability responses", async () => {
    const v2: WorkflowDefinition = {
      schemaVersion: 2,
      title: "Hybrid pipeline",
      goal: "Fetch, filter, and review",
      limits: { maxParallelNodes: 2, maxNodes: 12, maxAttempts: 2, maxAssignments: 24 },
      nodes: [
        { kind: "tool", id: "ls", dependsOn: [], serverId: "matscope", toolName: "list_files", arguments: { path: "." } },
        { kind: "if_else", id: "gate_cond", dependsOn: ["ls"], branches: [{ id: "ok", label: "OK", condition: "len(nodes.ls.outputs.entries) > 0" }], defaultBranchId: "empty" },
        { kind: "code", id: "analyze", dependsOn: ["gate_cond"], when: { sourceNode: "gate_cond", branchId: "ok" }, language: "python", script: "print('ok')" },
        { kind: "template", id: "merge", dependsOn: ["analyze"], template: "join", joinMode: "any_settled" },
      ],
    };
    expect(parseWorkflowDefinition(v2).schemaVersion).toBe(2);
    const request = vi.fn(async () => ({ valid: true, errors: [], warnings: [] }));
    const client = new WorkflowClient({ request }, "/ws");
    expect(await client.validate(v2)).toEqual({ valid: true, errors: [], warnings: [] });
    expect(request).toHaveBeenCalledWith("validate", { definition: v2 }, "/ws");
  });

  it("does not convert an unknown host state into a runnable workflow", async () => {
    const run = { schemaVersion: 1, engine: "matscope-local", runId: "run-1", revisionId: "revision-1", parentRunId: null, title: "Evidence review", goal: "Review", status: "probably-complete", control: "running", limits: definition.limits, assignmentsStarted: 0, nodes: [], sequence: 0, createdAt: 1, updatedAt: 1 };
    const client = new WorkflowClient({ request: async () => ({ schemaVersion: 1, drafts: [], runs: [run] }) });
    await expect(client.list()).rejects.toThrow("response state");
  });

  it("keeps revision conflicts visible to the editor", async () => {
    const client = new WorkflowClient({ request: async () => { throw new Error("Draft changed in another client"); } });
    await expect(client.reviseDraft("draft-1", 1, definition)).rejects.toThrow("changed in another client");
  });

  it("parses dual-engine status and sends explicit engine selection commands", async () => {
    const payload = {
      schemaVersion: 1,
      engine: "langgraph",
      defaultEngine: "langgraph",
      sourceRevision: "1.1.10",
      ready: true,
      error: null,
      installationState: "ready",
      installationPhase: "ready",
      engines: {
        langgraph: { schemaVersion: 1, engine: "langgraph", sourceRevision: "1.1.10", ready: true, error: null },
        evoflow: { schemaVersion: 1, engine: "evoflow", sourceRevision: "rev-1", ready: false, error: "Not installed" },
      },
    };
    const request = vi.fn(async () => payload);
    const client = new WorkflowClient({ request }, "/ws");
    const status = await client.engineStatus();
    expect(status.defaultEngine).toBe("langgraph");
    expect(status.engines?.evoflow.ready).toBe(false);
    await client.setDefaultEngine("evoflow");
    expect(request).toHaveBeenCalledWith("setDefaultEngine", { engine: "evoflow" }, "/ws");
    await client.installEngine("langgraph");
    expect(request).toHaveBeenCalledWith("installEngine", { engine: "langgraph" }, "/ws");
  });

  it("supports isolated testNode calls and run-scoped capability leases", async () => {
    const request = vi.fn(async (op: string) => {
      if (op === "testNode") {
        return {
          status: "needs_approval",
          nodeId: "py_1",
          pendingApproval: { requestId: "test-req-1", action: "workflow.code", resources: ["python"], kind: "permission" },
        };
      }
      if (op === "replyApproval") {
        return {
          schemaVersion: 1,
          engine: "langgraph",
          runId: "run-1",
          revisionId: "rev-1",
          parentRunId: null,
          title: "Hybrid",
          goal: "Goal",
          status: "running",
          control: "running",
          limits: definition.limits,
          assignmentsStarted: 1,
          approvedLeases: ["code:python"],
          nodes: [],
          sequence: 2,
          createdAt: 1,
          updatedAt: 2,
        };
      }
      throw new Error(`Unexpected op: ${op}`);
    });
    const client = new WorkflowClient({ request }, "/ws");
    const testRes = await client.testNode({
      definition,
      nodeId: "analysis",
      priorOutputs: { upstream: { ok: true } },
      approved: false,
    });
    expect(testRes.status).toBe("needs_approval");
    expect(request).toHaveBeenCalledWith(
      "testNode",
      {
        definition,
        nodeId: "analysis",
        inputs: undefined,
        priorOutputs: { upstream: { ok: true } },
        approved: false,
      },
      "/ws",
    );

    const snapshot = await client.replyApproval({
      runId: "run-1",
      nodeId: "py_1",
      requestId: "req-1",
      approved: true,
      leaseScope: "run",
    });
    expect(snapshot.approvedLeases).toEqual(["code:python"]);
    expect(request).toHaveBeenCalledWith(
      "replyApproval",
      {
        runId: "run-1",
        nodeId: "py_1",
        requestId: "req-1",
        approved: true,
        leaseScope: "run",
      },
      "/ws",
    );
  });
});
