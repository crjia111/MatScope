// Approved, workspace-scoped execution of the scientific skill catalog.
import { spawn, execFile } from "node:child_process";
import { createHash, randomUUID } from "node:crypto";
import { readFile, realpath, mkdir, readdir, writeFile, rename, stat } from "node:fs/promises";
import { dirname, isAbsolute, join, relative, resolve, sep } from "node:path";

export interface ScienceInput {
  skill: string;
  operation: string;
  action: "doctor" | "run" | "status" | "cancel";
  args?: string[];
  workflowId: string;
  taskId: string;
  runId?: string;
}

const skills = new Set(["materials-search", "literature-search", "paper-analysis", "structure-optimization",
  "thermal-conductivity", "thermal-screening", "synthesis-planning", "research-report", "phonon-analysis", "literature-knowledge", "crystal-generation", "materials-novelty", "phase-stability"]);
const token = /^[a-zA-Z0-9][a-zA-Z0-9_-]{0,79}$/;
const credentialNames = ["MP_API_KEY", "TAVILY_API_KEY", "GOOGLE_API_KEY"];
const pathOptions = new Set(["--input", "--papers", "--manifest", "--plan", "--evidence", "--screening", "--brief", "--relaxation", "--catalog", "--index-dir", "--output", "--workflow", "--plans", "--reflection", "--known-structures", "--known-manifest", "--phonons", "--literature", "--literature-review", "--attachment", "--report-json"]);

export const scienceTool = {
  name: "run_science_skill",
  description: "Run a discovered scientific skill in this session's workspace with approval. Discover the skill and read its instructions first. doctor checks the project .venv and models without installing or contacting services. run submits a tracked local job and returns its runId; poll status until it ends before using results. Repeating the same task reuses its running or successful job when inputs, code and environment match. cancel stops only a job from this workspace. Credentials come from configured services, never tool arguments or workspace .env files. Use distinct workflowId/taskId values; args are the operation's CLI argument array. Outputs stay under results and include execution.json, stdout.log, stderr.log and result.json.",
  input: { type: "object", properties: {
    skill: { type: "string", enum: [...skills] }, operation: { type: "string" },
    action: { type: "string", enum: ["doctor", "run", "status", "cancel"] },
    args: { type: "array", items: { type: "string" } }, workflowId: { type: "string" },
    taskId: { type: "string" }, runId: { type: "string" },
  }, required: ["skill", "operation", "action", "workflowId", "taskId"], additionalProperties: false },
} as const;

function contains(root: string, path: string): boolean {
  const rel = relative(root, path);
  return rel !== ".." && !rel.startsWith(`..${sep}`) && !isAbsolute(rel);
}

export async function sciencePath(workspace: string, requested: string): Promise<string> {
  const root = await realpath(workspace);
  const path = resolve(root, requested);
  if (!contains(root, path)) throw new Error("Scientific inputs and outputs must stay inside the current workspace");
  let ancestor = path;
  for (;;) {
    try {
      if (!contains(root, await realpath(ancestor))) throw new Error("Scientific path crosses a linked workspace boundary");
      return path;
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
      ancestor = dirname(ancestor);
    }
  }
}

export function scienceCredentials(config: any, environment: NodeJS.ProcessEnv, connectors: string[]): NodeJS.ProcessEnv {
  const result: NodeJS.ProcessEnv = {};
  const value = (input: unknown): string | undefined => {
    if (typeof input !== "string") return undefined;
    const match = /^\{env:([A-Za-z_][A-Za-z0-9_]*)\}$/.exec(input);
    // Plain credentials must first be migrated into the OS credential store.
    return match ? environment[match[1]] : undefined;
  };
  for (const name of connectors) {
    const connector = config.mcp?.[name];
    if (connector?.enabled === false) continue;
    for (const key of credentialNames) {
      const secret = value(connector?.environment?.[key]);
      if (secret) result[key] = secret;
    }
  }
  const google = value(config.provider?.google?.options?.apiKey);
  if (google) result.GOOGLE_API_KEY = google;
  const model = typeof config.model === "string" ? config.model : "";
  const slash = model.indexOf("/");
  if (slash > 0) {
    const provider = model.slice(0, slash);
    const options = config.provider?.[provider]?.options;
    const secret = value(options?.apiKey);
    // This Python adapter speaks OpenAI-compatible chat, not other protocols.
    if (secret && (provider === "openai" || config.provider?.[provider]?.npm === "@ai-sdk/openai-compatible")) {
      result.OPENAI_API_KEY = secret;
      result.MODEL_USE = model.slice(slash + 1);
      result.OPENAI_BASE_URL = options?.baseURL || "https://api.openai.com/v1";
    }
  }
  return result;
}

export function requiredScienceCredentials(input: ScienceInput): string[] {
  if (input.skill === "materials-search") return ["MP_API_KEY"];
  if (input.skill === "literature-search") return input.operation === "plan-search" ? ["OPENAI_API_KEY", "OPENAI_BASE_URL", "MODEL_USE"] : ["TAVILY_API_KEY"];
  if (input.skill === "literature-knowledge") return ["GOOGLE_API_KEY"];
  if ((input.skill === "paper-analysis" && input.operation === "analyze-paper") ||
      (input.skill === "research-report" && input.operation === "write-report")) return ["OPENAI_API_KEY", "OPENAI_BASE_URL", "MODEL_USE"];
  return [];
}

async function atomic(path: string, value: unknown): Promise<void> {
  const temporary = `${path}.${randomUUID()}.tmp`;
  await writeFile(temporary, JSON.stringify(value, null, 2));
  await rename(temporary, path);
}

async function codeDigest(directory: string): Promise<string> {
  const boundary = await realpath(directory);
  const digest = createHash("sha256");
  const scan = async (folder: string): Promise<void> => {
    for (const name of (await readdir(folder)).sort()) {
      if (name === "__pycache__") continue;
      const path = join(folder, name);
      if (!contains(boundary, await realpath(path))) throw new Error("Scientific code or index crosses a linked directory boundary");
      const info = await stat(path);
      if (info.isDirectory()) await scan(path);
      else { digest.update(relative(directory, path)); digest.update(await readFile(path)); }
    }
  };
  await scan(directory);
  return digest.digest("hex");
}

async function inputDigests(workspace: string, paths: string[]): Promise<string[]> {
  const identities: string[] = [];
  const visited = new Set<string>();
  const scan = async (path: string): Promise<void> => {
    if (visited.has(path)) return;
    visited.add(path);
    const info = await stat(path).catch(() => undefined);
    if (!info) { identities.push(`${path}:missing`); return; }
    if (info.isDirectory()) { identities.push(`${path}:${await codeDigest(path)}`); return; }
    const contents = await readFile(path);
    identities.push(`${path}:${createHash("sha256").update(contents).digest("hex")}`);
    if (!path.endsWith(".json")) return;
    let document: unknown;
    try { document = JSON.parse(contents.toString("utf8")); } catch { return; }
    const walk = async (value: unknown): Promise<void> => {
      if (!value || typeof value !== "object") return;
      if (Array.isArray(value)) { for (const item of value) await walk(item); return; }
      for (const [key, item] of Object.entries(value)) {
        if (typeof item === "string" && ["path", "input", "prediction", "relaxation", "content_file", "cif"].includes(key) &&
            !/^[a-z]+:\/\//i.test(item) && /\.(json|cif|pdf|txt|docx|csv|png|md)$/i.test(item)) {
          const requested = key === "content_file" || key === "cif" ? resolve(dirname(path), item) : item;
          await scan(await sciencePath(workspace, requested));
        } else await walk(item);
      }
    };
    await walk(document);
  };
  for (const path of paths.sort()) await scan(path);
  return identities.sort();
}

const submissions = new Map<string, Promise<unknown>>();
// Workspace metadata alone cannot authorize killing an arbitrary PID.
const liveJobs = new Map<string, number>();

export async function runScience(
  workspace: string, skillPath: string, input: ScienceInput, credentials: NodeJS.ProcessEnv,
): Promise<unknown> {
  if (!skills.has(input.skill) || !token.test(input.workflowId) || !token.test(input.taskId) ||
      (input.runId !== undefined && !token.test(input.runId))) throw new Error("Invalid scientific task identifier");
  const directory = dirname(skillPath);
  const config = JSON.parse(await readFile(join(directory, "references/runtime.json"), "utf8"));
  if (!Object.prototype.hasOwnProperty.call(config.operations, input.operation)) throw new Error("This operation is not registered by the selected skill");
  if (input.operation === "setup-models") throw new Error("Model installation belongs to the approved asset setup flow, not scientific jobs");
  const root = await realpath(workspace);
  const taskDirectory = await sciencePath(root, `results/research/${input.workflowId}/tasks/${input.taskId}`);
  const args = input.args ?? [];
  if (args.length > 100 || args.some((arg) => typeof arg !== "string" || arg.includes("\0") || arg.length > 20000)) throw new Error("Invalid scientific operation arguments");
  for (const [name, secret] of Object.entries(credentials)) {
    if (name.endsWith("_KEY") && secret && args.some((arg) => arg.includes(secret))) throw new Error("Credentials must not appear in scientific arguments");
  }
  const inputs: string[] = [];
  let pathOption: string | undefined;
  for (const arg of args) {
    const [flag, inline] = arg.split(/=(.*)/s);
    if (flag === "--out-dir" || flag.startsWith("--workspace") || flag.startsWith("--credential") || flag.startsWith("--api-key")) throw new Error("The host owns output paths and credentials");
    if (arg.startsWith("--")) {
      pathOption = pathOptions.has(flag) ? flag : undefined;
      if (flag === "--model-path" || flag === "--model-dir" || flag === "--atom-init") throw new Error("The host uses the selected skill's pinned model assets");
      if (pathOption && inline !== undefined) inputs.push(await sciencePath(root, inline));
    } else if (pathOption) inputs.push(await sciencePath(root, arg));
  }
  const runDirectory = input.runId ? await sciencePath(root, join(taskDirectory, input.runId)) : undefined;
  if (input.action === "status" || input.action === "cancel") {
    if (!runDirectory) throw new Error("status and cancel require the submitted runId");
    const request = JSON.parse(await readFile(join(runDirectory, "request.json"), "utf8"));
    if (request.skill !== input.skill || request.operation !== input.operation) throw new Error("Run does not belong to this task");
    let execution: any;
    try { execution = JSON.parse(await readFile(join(runDirectory, "execution.json"), "utf8")); }
    catch (error) { if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error; }
    if (input.action === "cancel" && !execution) {
      if (!Number.isInteger(request.pid) || liveJobs.get(runDirectory) !== request.pid) {
        throw new Error("Cancellation requires a process owned by this runtime; a restored PID needs independent host verification");
      }
      if (process.platform === "win32") {
        await new Promise<void>((done, fail) => execFile("taskkill", ["/PID", String(request.pid), "/T", "/F"], { windowsHide: true }, (error) => error ? fail(new Error("Unable to cancel the recorded process")) : done()));
      } else { process.kill(-request.pid, "SIGTERM"); }
      execution = { status: "cancelled", run_id: input.runId, ended_at: Date.now() };
      await atomic(join(runDirectory, "execution.json"), execution);
      liveJobs.delete(runDirectory);
    }
    if (!execution) {
      try { process.kill(request.pid, 0); }
      catch {
        // The process can finish between the first marker read and the PID
        // check. Re-read the atomic terminal marker before declaring a crash.
        try { execution = JSON.parse(await readFile(join(runDirectory, "execution.json"), "utf8")); }
        catch { execution = { status: "interrupted", run_id: input.runId }; }
      }
    }
    let result;
    if (execution) {
      liveJobs.delete(runDirectory);
      try { result = JSON.parse(await readFile(join(runDirectory, "result.json"), "utf8")); } catch { /* execution failure can precede result creation */ }
    }
    return { ...request, status: execution?.status ?? "running", execution, result,
      process_identity_verified: !!execution || liveJobs.get(runDirectory) === request.pid,
      output_directory: relative(root, runDirectory).split(sep).join("/") };
  }
  // POSIX venv interpreters normally link to the system Python. Check the
  // environment directory boundary rather than rejecting that normal link.
  const venv = await sciencePath(root, ".venv");
  const interpreter = join(venv, process.platform === "win32" ? "Scripts/python.exe" : "bin/python");
  const env = { ...process.env };
  for (const key of Object.keys(env)) if (/(KEY|TOKEN|SECRET|PASSWORD|CREDENTIAL|AUTH)/i.test(key) ||
      /^(?:OPENAI_BASE_URL|MODEL_USE|PYTHONPATH|PYTHONHOME|SCIMESH_OUTPUT_DIR|SCIMESH_RUN_ID|SCIMESH_OPERATION)$/.test(key)) delete env[key];
  Object.assign(env, credentials, { SCIMESH_WORKSPACE_ROOT: root, PYTHONDONTWRITEBYTECODE: "1", PYTHONUTF8: "1" });
  const runner = join(directory, "scripts/runtime.py");
  const doctor = await new Promise<string>((done, fail) => execFile(interpreter, ["-B", runner, "doctor", input.operation, ...args, "--json"],
    { cwd: root, env, windowsHide: true, timeout: 120000, maxBuffer: 1000000 }, (error, stdout) => {
      if (stdout) done(stdout); else if (error) fail(new Error("Project .venv is unavailable; install this skill's dependencies through the approval workflow")); else done(stdout);
    }));
  const readiness = JSON.parse(doctor.trim());
  if (input.action === "doctor" || readiness.status !== "ready") return readiness;
  let codeHash = await codeDigest(join(directory, "scripts"));
  if (input.skill === "thermal-conductivity") {
    codeHash = createHash("sha256").update(codeHash)
      .update(await readFile(join(directory, "..", "thermal-screening", "scripts", "runtime.py"))).digest("hex");
  }
  const digest = createHash("sha256").update(codeHash)
    .update(JSON.stringify([input.skill, input.operation, args, config, readiness.environment, credentials.MODEL_USE, credentials.OPENAI_BASE_URL]));
  for (const identity of await inputDigests(root, inputs)) digest.update(identity);
  const fingerprint = digest.digest("hex");
  const key = `${taskDirectory}:${fingerprint}`;
  const existing = submissions.get(key);
  if (existing) return existing;
  const submission = (async () => {
    await mkdir(taskDirectory, { recursive: true });
    for (const name of await readdir(taskDirectory)) {
      if (!token.test(name)) continue;
      try {
        const prior = JSON.parse(await readFile(join(taskDirectory, name, "request.json"), "utf8"));
        if (prior.fingerprint !== fingerprint) continue;
        const state: any = await runScience(root, skillPath, { ...input, action: "status", runId: name }, credentials);
        if (["running", "succeeded", "partial"].includes(state.status)) return { ...state, reused: true };
      } catch { /* an incomplete or unrelated submission is never reused */ }
    }
    const runId = randomUUID();
    const output = await sciencePath(root, join(taskDirectory, runId));
    await mkdir(output, { recursive: true });
    Object.assign(env, { SCIMESH_OUTPUT_DIR: output, SCIMESH_WORKFLOW_ID: input.workflowId, SCIMESH_TASK_ID: input.taskId, SCIMESH_RUN_ID: runId });
    const child = spawn(interpreter, ["-B", runner, "run", input.operation, ...args], { cwd: root, env, detached: true, windowsHide: true, stdio: "ignore" });
    await new Promise<void>((done, fail) => { child.once("spawn", done); child.once("error", () => fail(new Error("Scientific process could not start"))); });
    child.unref();
    if (child.pid) liveJobs.set(output, child.pid);
    const argv = [interpreter, "-B", runner, "run", input.operation, ...args];
    const quote = (value: string) => process.platform === "win32" ? `'${value.replaceAll("'", "''")}'` : `'${value.replaceAll("'", "'\"'\"'")}'`;
    const request = { schema_version: 1, workflow_id: input.workflowId, task_id: input.taskId, run_id: runId,
      skill: input.skill, operation: input.operation, pid: child.pid, fingerprint, started_at: Date.now(), argv,
      code_sha256: codeHash, model_assets: config.assets ?? {},
      command: (process.platform === "win32" ? "& " : "") + argv.map(quote).join(" ") };
    await atomic(join(output, "request.json"), request);
    return { ...request, status: "submitted", output_directory: relative(root, output).split(sep).join("/") };
  })();
  submissions.set(key, submission);
  try { return await submission; } finally { submissions.delete(key); }
}
