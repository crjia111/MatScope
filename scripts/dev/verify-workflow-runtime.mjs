// Runs the pinned binary against a deterministic local provider. No account or
// external inference service is used. All configuration is temporary.
import assert from "node:assert/strict";
import { spawn, execFileSync } from "node:child_process";
import { createServer } from "node:http";
import { createHash } from "node:crypto";
import { mkdtemp, mkdir, writeFile, readFile, link, rm, cp } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const binary = process.env.OPENCODE_LIVE_BIN;
// Optional: a built `osd` executable. It is copied into the temporary tree so
// runtime::sidecar_bin finds only the isolated pinned OpenCode beside it.
const workflowHostBinary = process.env.OSD_WORKFLOW_HOST_BIN;
if (!binary) throw new Error("Set OPENCODE_LIVE_BIN to the bundled OpenCode 2.2.5 executable.");
assert.match(execFileSync(binary, ["--version"], { encoding: "utf8", windowsHide: true }).trim(), /^(?:opencode v)?2\.2\.5$/);
const repository = resolve(fileURLToPath(new URL("../..", import.meta.url)));
const root = await mkdtemp(join(tmpdir(), "matscope-workflow-"));
assert.equal(dirname(root), resolve(tmpdir()));
const workspace = join(root, "workspace");
const profile = join(root, "profile");
const password = "synthetic-workflow-verification";
const requests = [];
let approvalSent = false;
async function put(path, content) {
  await mkdir(dirname(path), { recursive: true });
  await writeFile(path, content);
}
const provider = createServer(async (request, response) => {
  let data = "";
  for await (const chunk of request) data += chunk;
  if (request.url === "/v1/models") {
    response.setHeader("Content-Type", "application/json");
    response.end(JSON.stringify({ data: [{ id: "fixture" }] }));
    return;
  }
  try {
    const body = JSON.parse(data);
    requests.push(body);
    const text = (body.messages ?? []).map(message => typeof message.content === "string" ? message.content : (message.content ?? []).map(part => part.text ?? "").join("\n")).join("\n");
    const assignmentId = /"assignmentId"\s*:\s*"([^"]+)"/.exec(text)?.[1] ?? (text.includes("workflow-assignment-fixture") ? "workflow-assignment-fixture" : null);
    const plannedNode = (id, expertId) => ({ kind: "agent", id, expertId, goal: "Inspect the requested evidence and return the structured handoff.", model: { kind: "inherit-expert" }, dependsOn: [], inputs: [], viewpoint: null, outputContract: { artifacts: [], requireEvidence: false } });
    const plannedDefinition = { schemaVersion: 1, title: "Generated temporary research workflow", goal: "Compare evidence using two configured native experts.", nodes: [plannedNode("generated-a", "materials-data"), plannedNode("generated-b", "data-analyst"), { kind: "template", id: "generated-join", dependsOn: ["generated-a", "generated-b"], template: "join" }], canvas: { positions: { "generated-a": { x: 20, y: 30 }, "generated-b": { x: 300, y: 30 }, "generated-join": { x: 150, y: 220 } } }, limits: { maxParallelNodes: 2, maxNodes: 12, maxAttempts: 2, maxAssignments: 24 } };
    const content = text.includes("SCIMESH_WORKFLOW_PLAN_V1") ? JSON.stringify(plannedDefinition) : assignmentId
      ? JSON.stringify({ protocol: "matscope.expert.result", schemaVersion: 1, assignmentId, status: "complete", summary: "Verified local execution", evidence: [], artifacts: [], limitations: [] })
      : "READY";
    const approval = text.includes("approval-fixture") && body.tools?.length && !approvalSent;
    if(approval) approvalSent=true;
    const validation = text.includes("explicit tool compatibility test") && body.tools?.some(tool => tool.function?.name === "matscope_validation") && !body.messages.some(message => message.role === "tool");
    const toolName = body.tools?.some(tool => tool.function?.name === "shell") ? "shell" : "execute";
    const call = validation ? { id: "call_validation_fixture", type: "function", function: { name: "matscope_validation", arguments: "{}" } } : approval ? { id: "call_approval_fixture", type: "function", function: { name: toolName, arguments: JSON.stringify(toolName === "shell" ? {command:"echo matscope-approval-fixture"} : {code:'return await tools.shell({command:"echo matscope-approval-fixture"})'}) } } : null;
    if (body.stream) {
      response.writeHead(200, { "Content-Type": "text/event-stream", "Cache-Control": "no-cache" });
      for (const chunk of [
        { choices: [{ index: 0, delta: call ? {role:"assistant",tool_calls:[{index:0,...call}]} : { role: "assistant", content }, finish_reason: null }] },
        { choices: [{ index: 0, delta: {}, finish_reason: call ? "tool_calls" : "stop" }], usage: { prompt_tokens: 10, completion_tokens: 5, total_tokens: 15 } },
      ]) response.write(`data: ${JSON.stringify({ id: "chatcmpl_fixture", object: "chat.completion.chunk", created: Math.floor(Date.now() / 1000), model: "fixture", ...chunk })}\n\n`);
      response.end("data: [DONE]\n\n");
    } else {
      response.setHeader("Content-Type", "application/json");
      response.end(JSON.stringify({ id: "chatcmpl_fixture", object: "chat.completion", created: Math.floor(Date.now() / 1000), model: "fixture", choices: [{ index: 0, message: { role: "assistant", content }, finish_reason: "stop" }], usage: { prompt_tokens: 10, completion_tokens: 5, total_tokens: 15 } }));
    }
  } catch {
    response.writeHead(400).end("Invalid fixture request");
  }
});
await new Promise((done) => provider.listen(0, "127.0.0.1", done));
const providerPort = provider.address().port;
const portListener = createServer();
await new Promise((done) => portListener.listen(0, "127.0.0.1", done));
const port = portListener.address().port;
await new Promise((done) => portListener.close(done));
await mkdir(workspace, { recursive: true });
await mkdir(join(root,"home"), { recursive: true });
await cp(join(repository, "runtime", "agent-profile", "agent"), join(profile, "agents"), { recursive: true });

await put(join(profile, "agent.json"), JSON.stringify({
  schemaVersion: 1,
  plugin: [join(repository, "runtime", "osd-plugin").replaceAll("\\", "/"), "-opencode.config.skill", "-opencode.config.compatibility"],
  model: "verification/fixture",
  provider: { verification: { name: "Local deterministic fixture", npm: "@ai-sdk/openai-compatible", options: { baseURL: `http://127.0.0.1:${providerPort}/v1`, apiKey: "synthetic-only" }, models: { fixture: { name: "Fixture", limit: { context: 32000, output: 1024 } } } } },
  permission: { bash: "ask", external_directory: "deny", webfetch: "ask" },
}));
let diagnostic = "";
const server = spawn(binary, ["serve", "--hostname", "127.0.0.1", "--port", String(port)], {
  cwd: workspace, windowsHide: true, stdio: ["ignore", "ignore", "pipe"],
  env: { ...process.env, HOME: join(root, "home"), USERPROFILE: join(root, "home"),
    XDG_CONFIG_HOME: join(root, "config"), XDG_DATA_HOME: join(root, "data"), XDG_CACHE_HOME: join(root, "cache"), XDG_STATE_HOME: join(root, "state"),
    OPENCODE_CONFIG_DIR: profile, OPENCODE_CONFIG: join(profile, "agent.json"), OPENCODE_CONFIG_CONTENT: undefined,
    OPENCODE_CONFIG_PROJECT_DISABLE: "1", OPENCODE_DISABLE_CLAUDE_CODE: "1", OPENCODE_DISABLE_MODELS_FETCH: "1", OPENCODE_SERVER_PASSWORD: password },
});
server.stderr.on("data", (chunk) => { diagnostic = (diagnostic + chunk.toString()).slice(-12000); });
server.on("error", (error) => { diagnostic += error.message; });
async function api(path, body) {
  const url = new URL(`http://127.0.0.1:${port}/api/${path}`);
  url.searchParams.set("location[directory]", workspace);
  const response = await fetch(url, { method: body ? "POST" : "GET", headers: { Authorization: `Basic ${Buffer.from(`opencode:${password}`).toString("base64")}`, ...(body ? { "Content-Type": "application/json" } : {}) }, ...(body ? { body: JSON.stringify(body) } : {}), signal: AbortSignal.timeout(10000) });
  if (!response.ok) throw new Error(`${path}: HTTP ${response.status} ${await response.text()}`);
  const text = await response.text();
  return text ? JSON.parse(text) : { data: null };
}
async function waitFor(check, timeout = 30000, child = server, diagnostics = () => diagnostic) {
  const deadline = Date.now() + timeout;
  let last;
  while (Date.now() < deadline) {
    try { const result = await check(); if (result) return result; } catch (error) { last = error; }
    if (child.exitCode !== null) throw new Error(`Runtime exited: ${diagnostics()}`);
    await new Promise((done) => setTimeout(done, 200));
  }
  throw new Error(`Verification timed out: ${last ?? diagnostics()}`);
}

async function copyExecutable(source, target) {
  await mkdir(dirname(target), { recursive: true });
  try { await link(resolve(source), target); }
  catch { await cp(source, target); }
}

async function stop(child) {
  if (!child?.pid || child.exitCode !== null) return;
  const exited = new Promise(done => child.once("exit", done));
  if (process.platform === "win32") {
    // The CLI's OpenCode child has CREATE_NO_WINDOW and does not receive a
    // console signal. Terminate this temporary process tree by its exact PID.
    try { execFileSync("taskkill", ["/PID", String(child.pid), "/T", "/F"], { windowsHide: true, stdio: "ignore" }); }
    catch { child.kill(); }
  } else child.kill("SIGTERM");
  await exited;
}

async function verifyWorkflowHost() {
  if (!workflowHostBinary) return;
  const directory = join(root, "host");
  const resources = join(directory, "resources");
  const state = join(directory, "state");
  const hostWorkspace = join(directory, "workspace");
  const hostHome = join(directory, "home");
  const executable = join(directory, process.platform === "win32" ? "osd.exe" : "osd");
  await Promise.all([mkdir(hostWorkspace, { recursive: true }), mkdir(hostHome, { recursive: true }),
    copyExecutable(workflowHostBinary, executable), copyExecutable(binary, join(directory, process.platform === "win32" ? "opencode.exe" : "opencode")),
    cp(join(repository, "runtime", "osd-plugin"), join(resources, "osd-plugin"), { recursive: true }),
    cp(join(repository, "runtime", "computer"), join(resources, "computer"), { recursive: true }),
    cp(join(repository, "runtime", "agent-profile"), join(resources, "profile"), { recursive: true }),
    cp(join(repository, "runtime", "skills", "core"), join(resources, "skills-core"), { recursive: true }),
    cp(join(repository, "runtime", "workflow"), join(resources, "workflow"), { recursive: true }),
  ]);
  await put(join(state, "runtime", "agent", "agent.json"), JSON.stringify({
    schemaVersion: 1, model: "verification/fixture", plugin: ["-opencode.config.skill", "-opencode.config.compatibility"],
    provider: { verification: { name: "Local deterministic fixture", npm: "@ai-sdk/openai-compatible", options: { baseURL: `http://127.0.0.1:${providerPort}/v1`, apiKey: "{env:SCIMESH_FIXTURE_KEY}" }, models: { fixture: { name: "Fixture", limit: { context: 32000, output: 1024 } } } } },
  }));
  const listener = createServer();
  await new Promise(done => listener.listen(0, "127.0.0.1", done));
  const gatewayPort = listener.address().port;
  await new Promise(done => listener.close(done));
  const token = "synthetic-isolated-workflow-host-token";
  let hostDiagnostic = "";
  const host = spawn(executable, ["server", "--resources", resources, "--state-dir", state, "--workspace", hostWorkspace, "--port", String(gatewayPort), "--token", token], {
    cwd: directory, windowsHide: true, stdio: ["ignore", "pipe", "pipe"],
    env: { ...process.env, HOME: hostHome, USERPROFILE: hostHome, SCIMESH_FIXTURE_KEY: "synthetic-only", OPENCODE_DISABLE_MODELS_FETCH: "1", OPENCODE_CONFIG_CONTENT: undefined,
      XDG_CONFIG_HOME: join(directory, "config"), XDG_DATA_HOME: join(directory, "data"), XDG_CACHE_HOME: join(directory, "cache"), XDG_STATE_HOME: join(directory, "xdg-state") },
  });
  for (const output of [host.stdout, host.stderr]) output.on("data", chunk => { hostDiagnostic = (hostDiagnostic + chunk.toString()).slice(-16000); });
  host.on("error", error => { hostDiagnostic += error.message; });
  async function workflow(operation, input = null) {
    const response = await fetch(`http://127.0.0.1:${gatewayPort}/v1/workflows/request`, {
      method: "POST", headers: { Authorization: `Bearer ${token}`, "Content-Type": "application/json" },
      body: JSON.stringify({ operation, input }), signal: AbortSignal.timeout(60000),
    });
    const value = await response.json();
    if (!response.ok) throw new Error(`${operation}: HTTP ${response.status} ${JSON.stringify(value)}`);
    return value;
  }
  const agent = (id, goal, artifacts = []) => ({ kind: "agent", id, expertId: "materials-data", goal, model: { kind: "inherit-expert" }, dependsOn: [], inputs: [], viewpoint: null, outputContract: { artifacts, requireEvidence: false } });
  const definition = (nodes, title) => ({ schemaVersion: 1, title, goal: "Verify real host scheduling against a local deterministic provider", nodes, limits: { maxParallelNodes: 2, maxNodes: 8, maxAttempts: 1, maxAssignments: 8 } });
  const publish = async value => {
    const draft = await workflow("createDraft", value);
    return workflow("publish", { draftId: draft.id, expectedRevision: draft.revision });
  };
  const finished = async runId => waitFor(async () => {
    const snapshot = await workflow("inspect", { runId });
    return ["complete", "failed", "recovery_required", "paused", "cancelled"].includes(snapshot.status) ? snapshot : null;
  }, 90000, host, () => hostDiagnostic);
  async function verifyModelSettings() {
    const headers = { Authorization: `Bearer ${token}`, "Content-Type": "application/json" };
    const settingsURL = `http://127.0.0.1:${gatewayPort}/v1/model-settings`;
    const configPath = join(state, "runtime", "agent", "agent.json");
    const settings = async () => {
      const response = await fetch(settingsURL, { headers, signal: AbortSignal.timeout(10000) });
      assert.equal(response.status, 200, "Model settings must be readable through the owner Gateway");
      return response.json();
    };
    const change = async value => {
      const before = await settings();
      const response = await fetch(settingsURL, {
        method: "PATCH", headers, body: JSON.stringify({ expectedRevision: before.revision, change: value }),
        signal: AbortSignal.timeout(30000),
      });
      const result = await response.json();
      assert.equal(response.status, 200, JSON.stringify(result));
      return result;
    };
    const native = async endpoint => {
      const url = new URL(`http://127.0.0.1:${gatewayPort}/api/${endpoint}`);
      url.searchParams.set("location[directory]", hostWorkspace);
      const response = await fetch(url, { headers, signal: AbortSignal.timeout(10000) });
      assert.equal(response.status, 200, `Native ${endpoint} inventory is unavailable`);
      return (await response.json()).data;
    };
    const nativeModel = (providerID, id, matches) => waitFor(async () => {
      const model = (await native("model")).find(value => value.providerID === providerID && value.id === id);
      return model && matches(model) ? model : null;
    }, 30000, host, () => hostDiagnostic);
    const config = async () => JSON.parse(await readFile(configPath, "utf8"));
    const providerId = "Lab_Exact-2026";
    const model = { id: "manual/2026:beta", name: "Exact manual model", context: 32000, output: 2048, reasoning: true, modalities: { input: ["text"], output: ["text"] }, variants: { high: { reasoningEffort: "high" } } };
    const sibling = { id: "sibling", name: "Preserved sibling", context: null, output: null, reasoning: null, modalities: null, variants: null };
    await change({ kind: "saveProvider", provider: { id: providerId, name: "A name independent of the native ID", npm: "@ai-sdk/openai-compatible", baseURL: `http://127.0.0.1:${providerPort}/v1` }, credential: { kind: "keep" } });
    await change({ kind: "saveModel", providerId, model });
    await change({ kind: "saveModel", providerId, model: sibling });
    const visible = await nativeModel(providerId, model.id, value => value.name === model.name && value.limit.context === 32000 && value.limit.output === 2048);
    assert.equal(visible.id, "manual/2026:beta", "The native model ID must survive without normalization");
    assert.equal(visible.providerID, "Lab_Exact-2026", "The native provider ID must survive without normalization");
    const edited = { ...model, name: "Edited manual model", context: 64000, output: 4096, reasoning: null, modalities: null, variants: null };
    await change({ kind: "saveModel", providerId, model: edited });
    await nativeModel(providerId, edited.id, value => value.name === edited.name && value.limit.context === 64000 && value.limit.output === 4096);
    const persisted = (await config()).provider[providerId];
    assert.equal(persisted.models.sibling.name, sibling.name);
    assert.ok(!Object.hasOwn(persisted.models[model.id], "reasoning"));
    assert.ok(!Object.hasOwn(persisted.models[model.id], "modalities"));
    assert.ok(!Object.hasOwn(persisted.models[model.id], "variants"));
    assert.equal(persisted.npm, "@ai-sdk/openai-compatible");
    await change({ kind: "deleteModel", providerId, modelId: model.id });
    assert.ok(!Object.hasOwn((await config()).provider[providerId].models, model.id));
    assert.equal((await config()).provider[providerId].models.sibling.name, sibling.name);
    await waitFor(async () => !(await native("model")).some(value => value.providerID === providerId && value.id === model.id), 30000, host, () => hostDiagnostic);
    await change({ kind: "deleteProvider", providerId });
    assert.ok(!Object.hasOwn((await config()).provider, providerId));
    await waitFor(async () => !(await native("model")).some(value => value.providerID === providerId), 30000, host, () => hostDiagnostic);

    const builtin = (await native("model")).find(value => value.providerID === "opencode" && value.type === "chat");
    assert.ok(builtin, "The pinned runtime must expose an OpenCode builtin model for adapter-preserving edits");
    const beforeBuiltin = (await config()).provider.opencode;
    await change({ kind: "saveModel", providerId: "opencode", model: { id: builtin.id, name: "Local builtin display override", context: 64000, output: 2048, reasoning: null, modalities: null, variants: null } });
    await nativeModel("opencode", builtin.id, value => value.name === "Local builtin display override" && value.limit.context === 64000 && value.limit.output === 2048);
    const builtinConfig = (await config()).provider.opencode;
    assert.deepEqual(Object.fromEntries(Object.entries(builtinConfig).filter(([key]) => key !== "models")), Object.fromEntries(Object.entries(beforeBuiltin ?? {}).filter(([key]) => key !== "models")), "Builtin model editing must preserve its native adapter and authentication options");
    assert.equal((await settings()).providers.find(value => value.id === "opencode").kind, "builtin");
    await change({ kind: "deleteModel", providerId: "opencode", modelId: builtin.id });
    await nativeModel("opencode", builtin.id, value => value.name === builtin.name);
    const beforeDisabled = requests.length;
    const removed = await change({ kind: "setProviderDisabled", providerId: "verification", disabled: true });
    assert.ok(removed.disabledProviders.includes("verification"));
    const denied = await fetch(`${settingsURL}/test`, { method: "POST", headers, body: JSON.stringify({ modelId: "verification/fixture", testType: "connectivity" }), signal: AbortSignal.timeout(10000) });
    assert.equal(denied.status, 200);
    assert.equal((await denied.json()).status, "failed", "A disabled provider must fail host admission");
    assert.equal(requests.length, beforeDisabled, "A disabled provider reached inference during admission");
    await change({ kind: "setProviderDisabled", providerId: "verification", disabled: false });
    assert.ok(!(await settings()).disabledProviders.includes("verification"));
    console.log("PASS: Real host model settings preserve exact OpenCode provider/model IDs, edit and clear native metadata, delete one sibling or its provider, and preserve builtin adapters during local overrides; provider removal and restore enforce host policy without inference.");
  }
  try {
    await waitFor(async () => {
      const experts = (await workflow("experts")).experts;
      return ["materials-data", "data-analyst"].every(id => experts.some(expert => expert.id === id));
    }, 90000, host, () => hostDiagnostic);
    const engine = await waitFor(async () => {
      const status = await workflow("engineStatus");
      return status.ready ? status : null;
    }, 180000, host, () => hostDiagnostic);
    assert.equal(engine.ready, true, JSON.stringify(engine));
    assert.equal(engine.wholeSdkImport, true);
    assert.equal(engine.packageName, "evoflow-harness");
    assert.equal(engine.packageVersion, "1.3.56");
    assert.deepEqual(await workflow("library"), { project: [], builtin: [] });
    const beforePlanning = await workflow("list");
    const generated = await workflow("generate", { goal: "Compare evidence using the configured materials and data analysis experts." });
    assert.equal(generated.title, "Generated temporary research workflow");
    assert.deepEqual(generated.nodes.map(node => node.id), ["generated-a", "generated-b", "generated-join"]);
    assert.ok(generated.nodes.filter(node => node.kind === "agent").every(node => node.model.kind === "inherit-expert"));
    assert.deepEqual(generated.canvas.positions["generated-a"], { x: 20, y: 30 });
    assert.deepEqual(await workflow("library"), { project: [], builtin: [] }, "Natural-language planning must not create library entries");
    const afterPlanning = await workflow("list");
    assert.deepEqual(afterPlanning.runs, beforePlanning.runs, "Planning must not start workflow runs");
    assert.deepEqual(afterPlanning.drafts, beforePlanning.drafts, "Planning must not create saved drafts");
    console.log("PASS: Actual OpenCode planner generated an editable temporary DAG, passed complete EvoFlow SDK validation, and created no workflow library entry or run.");
    await verifyModelSettings();
    const temporary = definition([
      agent("branch-a", "Inspect the first viewpoint and return the requested structured handoff."),
      { ...agent("branch-b", "Inspect the second viewpoint and return the requested structured handoff."), expertId: "data-analyst" },
      { kind: "template", id: "join", dependsOn: ["branch-a", "branch-b"], template: "join" },
    ], "Real native two-branch workflow");
    const started = await workflow("startTemporary", { definition: temporary, requestId: "fixture-two-branches" });
    assert.equal(started.engine, "evoflow");
    assert.equal(started.sourceRevision, "394cf42e52d1ddb4e5ee2c2b9a57057068e0dd0c");
    assert.deepEqual(await workflow("library"), { project: [], builtin: [] }, "Running a temporary workflow must not populate the library");
    assert.equal((await workflow("startTemporary", { definition: temporary, requestId: "fixture-two-branches" })).runId, started.runId);
    const snapshot = await finished(started.runId);
    if (snapshot.status !== "complete") {
      const sessions = await Promise.all(snapshot.nodes.flatMap(node => node.attempts.filter(attempt => attempt.sessionId).map(async attempt => {
        const response = await fetch(`http://127.0.0.1:${gatewayPort}/api/session/${encodeURIComponent(attempt.sessionId)}`, { headers: { Authorization: `Bearer ${token}` }, signal: AbortSignal.timeout(10000) });
        const history = await fetch(`http://127.0.0.1:${gatewayPort}/api/session/${encodeURIComponent(attempt.sessionId)}/message?limit=200&order=asc`, { headers: { Authorization: `Bearer ${token}` }, signal: AbortSignal.timeout(10000) });
        const historyBody = await history.json();
        const cursor = historyBody.cursor?.next;
        const pageChecks = cursor ? await Promise.all([true, false].map(async ordered => {
          const url = new URL(`http://127.0.0.1:${gatewayPort}/api/session/${encodeURIComponent(attempt.sessionId)}/message`);
          url.searchParams.set("limit", "200");
          url.searchParams.set("cursor", cursor);
          if (ordered) url.searchParams.set("order", "asc");
          const next = await fetch(url, { headers: { Authorization: `Bearer ${token}` }, signal: AbortSignal.timeout(10000) });
          return { ordered, status: next.status, body: await next.json() };
        })) : [];
        return { attemptId: attempt.id, session: await response.json(), history: historyBody, pageChecks };
      })));
      throw new Error(`Real workflow did not complete: ${JSON.stringify({ snapshot, sessions })}\n${hostDiagnostic}`);
    }
    assert.equal(snapshot.assignmentsStarted, 2);
    assert.ok(snapshot.nodes.every(node => node.status === "complete"));
    const branches = snapshot.nodes.filter(node => node.node.kind === "agent");
    assert.equal(new Set(branches.map(node => node.attempts[0].sessionId)).size, 2);
    assert.deepEqual(branches.map(node => node.binding.expertId), ["materials-data", "data-analyst"]);
    assert.ok(branches.every(node => node.binding.modelId === "verification/fixture"));
    const exported = await workflow("export", { runId: snapshot.runId });
    assert.equal(exported.engine, "evoflow");
    assert.equal(exported.snapshot.status, "complete");
    assert.ok(exported.events.length > 0);
    assert.equal(exported.events.at(-1).sequence, snapshot.sequence);
    const backup = await workflow("backup");
    const database = await readFile(join(hostWorkspace, backup.database.path));
    assert.equal(database.subarray(0, 16).toString(), "SQLite format 3\0");
    assert.equal(createHash("sha256").update(database).digest("hex"), backup.database.sha256);
    assert.ok(backup.runWatermarks.some(run => run.runId === snapshot.runId && run.status === "complete" && run.sequence === snapshot.sequence));
    const receipts = (await readFile(join(hostWorkspace, ".openscience", "workflow-runtime.jsonl"), "utf8")).trim().split("\n").map(line => JSON.parse(line));
    assert.equal(new Set(receipts.filter(receipt => receipt.workflowRunId === snapshot.runId).map(receipt => receipt.attemptId)).size, 2);
    assert.ok(receipts.every(receipt => receipt.model === "verification/fixture" && !Object.hasOwn(receipt, "text") && !Object.hasOwn(receipt, "input")));
    const missing = await publish(definition([
      agent("missing-output", "Return the requested structured handoff without producing the required artifact.", ["absent-fixture-result.json"]),
      { kind: "template", id: "blocked-join", dependsOn: ["missing-output"], template: "join" },
    ], "Missing artifact must block downstream"));
    const badStart = await workflow("start", { revisionId: missing.id, requestId: "fixture-missing-output" });
    const blocked = await finished(badStart.runId);
    assert.equal(blocked.status, "failed", JSON.stringify(blocked));
    assert.equal(blocked.nodes.find(node => node.node.id === "missing-output").status, "failed");
    assert.equal(blocked.nodes.find(node => node.node.id === "blocked-join").status, "blocked");
    const saved = await workflow("save", { scope: "project", definition: temporary });
    assert.equal(saved.version, 1);
    assert.equal((await workflow("library")).project.length, 1);
    const editedDefinition = { ...temporary, title: "Edited native workflow", canvas: { positions: { "branch-a": { x: 350, y: 220 } } } };
    const editedWorkflow = await workflow("save", { id: saved.id, scope: "project", definition: editedDefinition, expectedVersion: saved.version });
    assert.equal(editedWorkflow.version, 2);
    const promoted = await workflow("promote", { id: editedWorkflow.id, expectedVersion: editedWorkflow.version });
    assert.equal(promoted.scope, "builtin");
    const library = await workflow("library");
    assert.equal(library.project.length, 1);
    assert.equal(library.builtin.length, 1);
    assert.deepEqual(library.builtin[0].definition.canvas, editedDefinition.canvas);
    for (const testType of ["connectivity", "tools"]) {
      const before = requests.length;
      const response = await fetch(`http://127.0.0.1:${gatewayPort}/v1/model-settings/test`, {
        method: "POST", headers: { Authorization: `Bearer ${token}`, "Content-Type": "application/json" },
        body: JSON.stringify({ modelId: "verification/fixture", testType }), signal: AbortSignal.timeout(70000),
      });
      const tested = await response.json();
      assert.equal(response.status, 200, JSON.stringify(tested));
      assert.equal(tested.status, "passed", JSON.stringify(tested));
      assert.equal(tested.testType, testType);
      const calls = requests.slice(before);
      assert.ok(calls.length > 0);
      assert.ok(calls.every(body => (body.max_tokens ?? body.max_completion_tokens) === (testType === "tools" ? 128 : 16)));
      assert.ok(calls.every(body => testType === "tools" ? body.tools?.length === 1 && body.tools[0].function?.name === "matscope_validation" : !body.tools?.length));
      if (testType === "tools") assert.ok(calls.some(body => body.messages.some(message => message.role === "tool" && JSON.stringify(message.content).includes("SCIMESH_VALIDATION_READY"))));
    }
    const settingsURL = `http://127.0.0.1:${gatewayPort}/v1/model-settings`;
    const headers = { Authorization: `Bearer ${token}`, "Content-Type": "application/json" };
    const settings = await (await fetch(settingsURL, { headers })).json();
    assert.equal(settings.modelTests.filter(check => check.modelId === "verification/fixture" && check.status === "passed").length, 2);
    const edited = await fetch(settingsURL, { method: "PATCH", headers, body: JSON.stringify({ expectedRevision: settings.revision, change: { kind: "saveModel", providerId: "verification", model: { id: "fixture", name: "Edited fixture", context: 32000, output: 1024, reasoning: null, modalities: null, variants: null } } }), signal: AbortSignal.timeout(30000) });
    const changed = await edited.json();
    assert.equal(edited.status, 200, JSON.stringify(changed));
    assert.ok(changed.modelTests.every(check => check.status === "stale"));
    const reloaded = await (await fetch(settingsURL, { headers })).json();
    assert.ok(reloaded.modelTests.every(check => check.status === "stale"));
    console.log("PASS: Complete pinned EvoFlow SDK drove two actual OpenCode experts and a join through the owner Gateway; temporary runs did not populate the library, explicit save/edit/promotion persisted node positions, and receipts/backup/missing-output guards passed.");
    console.log("PASS: Real host connectivity/tools endpoints enforce output limits, expose only the inert validation fixture, persist separate results, and mark them stale after selected model edits.");
  } finally { await stop(host); }
}
async function submit(agent, text) {
  const { data: session } = await api("session", { title: `Verify ${agent}`, location: { directory: workspace }, metadata: { ai4s: { workflowRunId: "fixture-run", nodeId: agent, attemptId: "workflow-assignment-fixture" } } });
  await api(`session/${session.id}/agent`, { agent });
  await api(`session/${session.id}/model`, { model: { providerID: "verification", id: "fixture" } });
  await api(`session/${session.id}/prompt`, { text });
  return session;
}
async function turn(agent, text, allowFailure=false) {
  const session = await submit(agent,text);
  const messages = await waitFor(async () => {
    const { data } = await api(`session/${session.id}/message?limit=200&order=asc`);
    return data.some((message) => message.type === "idle") ? data : null;
  });
  const failure = messages.find((message) => ["assistant", "idle"].includes(message.type) && message.error);
  if (!allowFailure) assert.equal(failure,undefined,JSON.stringify(failure));
  return { session, messages };
}
try {
  const agents = await waitFor(async () => (await api("agent")).data, 90000);
  const expert = agents.find((agent) => agent.id === "materials-data");
  assert.equal(expert.mode, "subagent");
  assert.ok(expert.permissions.some((rule) => rule.action === "subagent" && rule.effect === "deny"));
  const analyst = agents.find((agent) => agent.id === "data-analyst");
  assert.equal(analyst.mode, "subagent");
  assert.ok(analyst.permissions.some((rule) => rule.action === "subagent" && rule.effect === "deny"));
  const probe = agents.find((agent) => agent.id === "model-validation");
  assert.equal(probe.hidden, true);
  assert.ok(probe.permissions.some((rule) => rule.action === "*" && rule.resource === "*" && rule.effect === "deny"));
  const assignment = await turn("materials-data", "Return a matscope.expert.result JSON for assignment workflow-assignment-fixture.");
  const assistant = assignment.messages.findLast((message) => message.type === "assistant");
  const result = JSON.parse(assistant.content.filter((part) => part.type === "text").map((part) => part.text).join("\n"));
  assert.equal(result.assignmentId, "workflow-assignment-fixture");
  const bound = (await api(`session/${assignment.session.id}`)).data;
  assert.equal(bound.agent, "materials-data");
  assert.equal(bound.model.providerID, "verification");
  assert.equal(bound.metadata.ai4s.workflowRunId, "fixture-run");
  const beforeProbe = requests.length;
  await turn("model-validation", "Reply READY. Do not use tools.");
  const probeCalls = requests.slice(beforeProbe).filter((body) => JSON.stringify(body.messages).includes("Reply READY"));
  assert.ok(probeCalls.length > 0);
  assert.ok(probeCalls.every((body) => !body.tools?.length), "Model validation must not expose tools");
  assert.ok(probeCalls.every((body) => (body.max_tokens ?? body.max_completion_tokens) === 16), "Probe output must be bounded at the actual provider request");
  assert.ok(Array.isArray((await api("permission/request")).data));
  const approvalSession = await submit("materials-data", "approval-fixture: run one echo command, subject to approval.");
  const approval = await waitFor(async () => (await api("permission/request")).data.find(item=>item.sessionID===approvalSession.id), 15000);
  assert.equal(approval.action,"shell");
  await api(`session/${approvalSession.id}/permission/${approval.id}/reply`, {decision:"reject"});
  assert.ok(!(await api("permission/request")).data.some(item => item.id === approval.id));
  // A denied Code Mode shell can leave the synthetic call waiting for another
  // model continuation. Stop that test turn explicitly before testing policy.
  await api(`session/${approvalSession.id}/interrupt`, {});
  await put(join(profile, "model-settings.json"), JSON.stringify({schemaVersion:1,disabledModels:["verification/fixture"]}));
  const beforeDisabled = requests.length;
  const disabled = await turn("materials-data", "This disabled model must not reach inference.", true);
  assert.equal(disabled.messages.at(-1).outcome,"failed", "Disabled model should be rejected before inference");
  assert.equal(requests.length, beforeDisabled, "A disabled expert model reached the provider");
  await put(join(profile, "model-settings.json"), JSON.stringify({ schemaVersion: 1, disabledModels: [], disabledProviders: ["verification"] }));
  const beforeProviderDisabled = requests.length;
  const providerDisabled = await turn("materials-data", "This removed provider must not reach inference.", true);
  assert.equal(providerDisabled.messages.at(-1).outcome, "failed", "A removed provider should be rejected at the native context hook");
  assert.equal(requests.length, beforeProviderDisabled, "A disabled provider bypassed the native context hook");
  assert.ok(requests.every((body) => body.model === "fixture"));
  console.log("PASS: OpenCode 2.2.5 binds native expert/model identities, preserves workflow metadata, returns structured handoffs and runs no-tool validation through the local deterministic provider.");
  await verifyWorkflowHost();
} finally {
  await stop(server);
  await new Promise((done) => provider.close(done));
  const target = resolve(root);
  assert.equal(dirname(target), resolve(tmpdir()), "Cleanup target must be a direct temporary child");
  await rm(target, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
