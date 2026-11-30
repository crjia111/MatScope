// @vitest-environment node
import { execFileSync } from "node:child_process";
import { mkdtemp, mkdir, readFile, rm, symlink, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { runScience, scienceCredentials, sciencePath, type ScienceInput } from "../../../../runtime/osd-plugin/science";

describe("scientific host boundaries and credentials", () => {
  it("resolves only OS-store references from permitted connectors", () => {
    const config = { mcp: { allowed: { environment: { MP_API_KEY: "{env:OSD_SECRET_mp}" } },
      blocked: { environment: { GOOGLE_API_KEY: "{env:OSD_SECRET_google}" } },
      plain: { environment: { TAVILY_API_KEY: "plain-must-not-be-exported" } } },
      model: "openai/test-model", provider: { openai: { options: { apiKey: "{env:OSD_SECRET_chat}" } } } };
    const result = scienceCredentials(config, { OSD_SECRET_mp: "synthetic-mp", OSD_SECRET_google: "synthetic-google", OSD_SECRET_chat: "synthetic-chat" }, ["allowed", "plain"]);
    expect(result.MP_API_KEY).toBe("synthetic-mp");
    expect(result.OPENAI_API_KEY).toBe("synthetic-chat");
    expect(result.MODEL_USE).toBe("test-model");
    expect(result.GOOGLE_API_KEY).toBeUndefined();
    expect(result.TAVILY_API_KEY).toBeUndefined();
    expect(Object.keys(result).some((key) => key.startsWith("OSD_SECRET_"))).toBe(false);
  });

  it("does not send another provider's credential to the OpenAI endpoint", () => {
    expect(scienceCredentials({ model: "anthropic/test", provider: { anthropic: { options: { apiKey: "{env:OSD_SECRET_chat}" } } } },
      { OSD_SECRET_chat: "synthetic" }, []).OPENAI_API_KEY).toBeUndefined();
  });
});

describe("persistent scientific jobs", () => {
  let root: string;
  const skillPath = resolve(import.meta.dirname, "../../../../runtime/skills/core/thermal-screening/SKILL.md");
  const input: ScienceInput = { skill: "thermal-screening", operation: "inspect-workflow", action: "run",
    workflowId: "fixture", taskId: "inspect", args: ["--workflow", "results/workflow.json"] };

  beforeAll(async () => {
    root = await mkdtemp(join(tmpdir(), "matscope-science-host-test-"));
    await mkdir(join(root, "results"));
    await writeFile(join(root, "results/workflow.json"), JSON.stringify({ schema_version: 1, workflow_id: "fixture", tasks: {} }));
    // This isolated stdlib environment installs nothing and never executes a model.
    execFileSync(process.env.SCIMESH_TEST_PYTHON || (process.platform === "win32" ? "python" : "python3"),
      ["-m", "venv", "--without-pip", join(root, ".venv")], { windowsHide: true, timeout: 60000 });
  }, 65000);

  afterAll(async () => {
    if (dirname(resolve(root)) !== resolve(tmpdir()) || !basename(root).startsWith("matscope-science-host-test-")) throw new Error("Unsafe temporary cleanup target");
    await rm(root, { recursive: true, force: true });
  });

  it("rejects sibling paths and linked output directories", async () => {
    await expect(sciencePath(root, "../foreign.json")).rejects.toThrow("current workspace");
    const outside = await mkdtemp(join(tmpdir(), "matscope-science-link-test-"));
    if (dirname(resolve(outside)) !== resolve(tmpdir()) || !basename(outside).startsWith("matscope-science-link-test-")) throw new Error("Unsafe cleanup target");
    try {
      await symlink(outside, join(root, "results/linked"), process.platform === "win32" ? "junction" : "dir");
      await expect(sciencePath(root, "results/linked/new.json")).rejects.toThrow("linked workspace boundary");
    } finally {
      await rm(join(root, "results/linked"), { force: true });
      await rm(outside, { recursive: true, force: true });
    }
  });

  it("submits, recovers and reuses an unchanged successful job", async () => {
    const submitted = await runScience(root, skillPath, input, {}) as { run_id: string; status: string; output_directory: string };
    expect(submitted.status).toBe("submitted");
    let result: { status: string; result?: { workflow_id: string } } = { status: "running" };
    for (let count = 0; count < 100 && ["running", "submitted"].includes(result.status); count++) {
      await new Promise((done) => setTimeout(done, 100));
      result = await runScience(root, skillPath, { ...input, action: "status", runId: submitted.run_id }, {}) as typeof result;
    }
    expect(result.status).toBe("succeeded");
    expect(result.result?.workflow_id).toBe("fixture");
    const request = JSON.parse(await readFile(join(root, submitted.output_directory, "request.json"), "utf8"));
    expect(request.fingerprint).toMatch(/^[a-f0-9]{64}$/);
    const repeated = await runScience(root, skillPath, input, {}) as { reused: boolean; run_id: string };
    expect(repeated.reused).toBe(true);
    expect(repeated.run_id).toBe(submitted.run_id);
  }, 30000);

  it("refuses to cancel a PID supplied only by workspace metadata", async () => {
    const folder = join(root, "results/research/fixture/tasks/inspect/forged");
    await mkdir(folder, { recursive: true });
    await writeFile(join(folder, "request.json"), JSON.stringify({ skill: input.skill, operation: input.operation, pid: process.pid }));
    await expect(runScience(root, skillPath, { ...input, action: "cancel", runId: "forged" }, {})).rejects.toThrow("owned by this runtime");
  });

  it("rejects host-owned outputs and unregistered operations", async () => {
    await expect(runScience(root, skillPath, { ...input, args: ["--out-dir", "results/other"] }, {})).rejects.toThrow("host owns output paths");
    await expect(runScience(root, skillPath, { ...input, operation: "unregistered" }, {})).rejects.toThrow("not registered");
  });

  it("invalidates cache when a referenced artifact changes without editing the manifest", async () => {
    const document = { schema_version: 1, workflow_id: "fixture", tasks: { source: { status: "complete", inputs: [],
      artifacts: [{ path: "results/source.txt", sha256: "recorded-before-edit" }] } } };
    await writeFile(join(root, "results/source.txt"), "first input");
    await writeFile(join(root, "results/workflow.json"), JSON.stringify(document));
    const task = { ...input, taskId: "nested-input" };
    const submitted = await runScience(root, skillPath, task, {}) as { run_id: string };
    const finish = async (runId: string) => {
      for (let count = 0; count < 100; count++) {
        const state = await runScience(root, skillPath, { ...task, action: "status", runId }, {}) as { status: string };
        if (state.status === "succeeded") return;
        if (state.status !== "running") throw new Error(`Unexpected job state: ${state.status}`);
        await new Promise((done) => setTimeout(done, 100));
      }
      throw new Error("Scientific fixture did not finish");
    };
    await finish(submitted.run_id);
    await writeFile(join(root, "results/source.txt"), "second input");
    const repeated = await runScience(root, skillPath, task, {}) as { run_id: string; reused?: boolean };
    expect(repeated.run_id).not.toBe(submitted.run_id);
    expect(repeated.reused).not.toBe(true);
    await finish(repeated.run_id);
  }, 30000);
});
