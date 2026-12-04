// MatScope's OpenCode plugin: what the app adds to every session.
//
// - The host tools: present_artifact, ssh_connect, computer.
// - The host UI contract (how to display an artifact) on every model request.
// - The browser lease: one browser per conversation, launched as Settings say.
// - The conversation a shell command runs for, as OSD_ORIGIN_SESSION, so `osd`
//   called from inside a conversation says where it comes from. The gateway
//   records it in the audit log and limits how fast one conversation may
//   message others, so two agents cannot talk to each other without end.
//
// OpenCode supplies `@opencode/plugin` to the plugins it loads; nothing here is
// installed from npm.
import { Plugin } from "@opencode/plugin";
import { ARTIFACT_PRESENTATION_SYSTEM, presentArtifact, presentArtifactTool, type PresentInput } from "./artifact";
import { applyBrowserLease } from "./browser";
import { removeConfigCredentials, ShellOrigins } from "./origin";
import { computerTool, runComputer } from "./computer";
import { sshConnect, sshConnectTool } from "./ssh";
import { registerAgentProfile } from "./agent-profile";
import { enforceModelPolicy } from "./model-policy";
import {
  WORKFLOW_ORCHESTRATION_SYSTEM,
  controlWorkflowRun,
  inspectWorkflowRun,
  listWorkflowCapabilities,
  listWorkflowExperts,
  patchComposedWorkflow,
  runComposedWorkflow,
  saveComposedWorkflow,
  startThermalResearch,
  submitThermalReview,
  validateComposedWorkflow,
  workflowControlTool,
  workflowInspectTool,
  workflowListCapabilitiesTool,
  workflowListExpertsTool,
  workflowPatchNodeTool,
  workflowRunTool,
  workflowSaveTool,
  workflowValidateTool,
  type ComposeWorkflowInput,
  type ComposeWorkflowNodeInput,
} from "./workflow";
import { readFile, realpath } from "node:fs/promises";
import { join } from "node:path";
import { scienceTool, runScience, scienceCredentials, requiredScienceCredentials, type ScienceInput } from "./science";

type ToolContext = {
  sessionID: string;
  agent: string;
  messageID: string;
  id: string;
  signal?: AbortSignal;
};

export default Plugin.define({
  id: "open-science-desktop",
  async setup(ctx: any) {
    const cleanupAgentProfile = await registerAgentProfile(ctx);
    let scienceCatalog = new Map<string, string>();
    let scienceConnectors: string[] = [];
    const scienceSkills = await ctx.skill.transform((editor: any) => {
      scienceCatalog = new Map(editor.list().filter((skill: any) => typeof skill.path === "string").map((skill: any) => [skill.id, skill.path]));
    });
    const scienceMcp = await ctx.mcp.transform((editor: any) => {
      scienceConnectors = editor.list().map(([name]: [string, unknown]) => name);
    });
    // The folder a session works in: tools run for many sessions, and the
    // plugin's own location is only where it was loaded.
    const workspaceOf = async (sessionID: string): Promise<string> => {
      const session = await ctx.session.get({ sessionID });
      const directory = session?.location?.directory;
      if (typeof directory !== "string" || !directory) throw new Error("this session has no workspace folder");
      return directory;
    };

    await ctx.tool.transform((editor: any) => {
      editor.add({
        name: "submit_review",
        description: "Submit the current thermal data or literature review after writing its assigned JSON file. The workflow host checks the artifact and records the handoff.",
        input: { type: "object", properties: {}, additionalProperties: false },
        options: { codemode: false },
        execute: async (_input: Record<string, never>, context: ToolContext) => {
          try {
            return { content: await submitThermalReview(await workspaceOf(context.sessionID), context.sessionID) };
          } catch (error) {
            return { content: JSON.stringify({ error: error instanceof Error ? error.message : "Review submission failed" }) };
          }
        },
      });
      editor.add({
        name: "start_thermal_research",
        description: "Submit a validated brief to start a thermal conductivity materials research workflow. Intended for the initiating primary agent after loading materials-research.",
        input: { type: "object", properties: {
          query: { type: "string" }, required_elements: { type: "array", items: { type: "string" } },
          excluded_elements: { type: "array", items: { type: "string" } },
          formulas: { type: "array", items: { type: "string" } },
          reference_formulas: { type: "array", items: { type: "string" } },
          target: { type: "object", properties: { kind: { enum: ["point", "range"] },
            value: { type: "number" }, tolerance: { type: "number" },
            min: { type: "number" }, max: { type: "number" } }, required: ["kind"], additionalProperties: false },
          temperature_k: { type: "number" }, pressure_gpa: { type: "number" },
          finite_temperature: { type: "boolean" }, known_limit: { type: "integer" },
          generated_limit: { type: "integer" }, transport_limit: { type: "integer" },
          phase_reference_limit: { type: "integer", minimum: 1, maximum: 500 },
          transport_timeout_seconds: { type: "integer", minimum: 1, maximum: 86400 },
          experiment: { type: "boolean" },
          report_language: { enum: ["en", "zh"] },
          report_archive: { type: "boolean" },
        }, required: ["query", "required_elements", "target"], additionalProperties: false },
        options: { codemode: false },
        execute: async (brief: unknown, context: ToolContext) => {
          const profile = process.env.OPENCODE_CONFIG_DIR;
          const skill = scienceCatalog.get("materials-research");
          if (!profile || !skill || await realpath(skill) !== await realpath(join(profile, "skills", "materials-research", "SKILL.md"))) {
            throw new Error("The bundled materials-research guide is not available");
          }
          const assert = (action: string, resources: string[]) => ctx.permission.assert({
            sessionID: context.sessionID, agent: context.agent,
            source: { type: "tool", messageID: context.messageID, id: context.id }, action, resources, save: [],
          });
          await assert("skill", ["materials-research"]);
          await assert("workflow_run", ["Thermal conductivity materials research"]);
          const guide = await readFile(skill, "utf8");
          return { content: [{ type: "text", text: await startThermalResearch(await workspaceOf(context.sessionID), context, guide, brief) }] };
        },
      });
      editor.add({
        name: "matscope_validation",
        description: "An inert model compatibility fixture. Returns READY without any external effects.",
        input: { type: "object", properties: {}, additionalProperties: false },
        options: { codemode: false },
        execute: async (_input: unknown, context: ToolContext) => {
          if (context.agent !== "model-tool-validation") throw new Error("The validation fixture is restricted to explicit model tests");
          return { content: "SCIMESH_VALIDATION_READY" };
        },
      });
      editor.add({
        ...scienceTool,
        options: { codemode: false },
        execute: async (input: ScienceInput, context: ToolContext) => {
          const path = scienceCatalog.get(input.skill);
          if (!path) throw new Error("The scientific skill is unavailable in this workspace");
          const assert = (action: string, resources: string[]) => ctx.permission.assert({
            sessionID: context.sessionID, agent: context.agent,
            source: { type: "tool", messageID: context.messageID, id: context.id }, action, resources, save: resources,
          });
          await assert("skill", [input.skill]);
          if (input.action !== "status") {
            // Use the shell gate even though execution uses an argv array.
            await assert("bash", [`python science-skill ${input.skill} ${input.operation} ${input.action} ${JSON.stringify(input.args ?? [])}`]);
          }
          if (input.action === "run" || input.action === "cancel") {
            await assert("science_execution", [`${input.skill} ${input.operation} ${JSON.stringify(input.args ?? [])}`]);
          }
          const needed = requiredScienceCredentials(input);
          const credentials: NodeJS.ProcessEnv = {};
          const profile = process.env.OPENCODE_CONFIG_DIR;
          // Project/user overrides can execute after approval, but private
          // credentials are exposed only to the trusted deployed bundle.
          if (profile && needed.length && input.action !== "status" && input.action !== "cancel" &&
              await realpath(path) === await realpath(join(profile, "skills", input.skill, "SKILL.md")).catch(() => "")) {
            const config = JSON.parse(await readFile(join(profile, "agent.json"), "utf8"));
            const permitted: string[] = [];
            for (const name of scienceConnectors) {
              if (!needed.some((key) => config.mcp?.[name]?.environment?.[key])) continue;
              await assert(`${name.replace(/[^a-zA-Z0-9_-]/g, "_")}_*`, ["*"]);
              permitted.push(name);
            }
            const configured = scienceCredentials(config, process.env, permitted);
            for (const key of needed) if (configured[key]) credentials[key] = configured[key];
          }
          // Search, downloads and remote model inference retain their own gate.
          if (input.action === "run" && (["materials-search", "literature-search", "paper-analysis", "literature-knowledge"].includes(input.skill) || needed.length)) {
            await assert("webfetch", ["scientific-skill-network"]);
          }
          const result = await runScience(await workspaceOf(context.sessionID), path, input, credentials);
          return { content: [{ type: "text", text: JSON.stringify(result) }] };
        },
      });
      // Called directly, never through Code Mode: the app recognizes these
      // calls by name to act on them (show the artifact, open the sign-in).
      editor.add({
        ...presentArtifactTool,
        options: { codemode: false },
        execute: async (input: PresentInput, context: ToolContext) => ({
          content: await presentArtifact(await workspaceOf(context.sessionID), input),
        }),
      });
      editor.add({
        ...sshConnectTool,
        options: { codemode: false },
        execute: async (input: { host: string }, context: ToolContext) => ({
          content: await sshConnect(input, context.signal),
        }),
      });
      editor.add({
        ...computerTool,
        options: { codemode: false },
        execute: async (input: Record<string, unknown>, context: ToolContext) => {
          // Reading the screen is reading the user's mail and messages, so the
          // whole tool is gated: the rules decide (approve mode asks once,
          // "always" saves it), and a deny blocks it.
          await ctx.permission.assert({
            sessionID: context.sessionID,
            agent: context.agent,
            source: { type: "tool", messageID: context.messageID, id: context.id },
            action: "computer",
            resources: [String(input.app ?? input.action ?? "*")],
            save: ["*"],
          });
          const { output, screenshotPath } = await runComputer(input);
          return screenshotPath
            ? { content: [{ type: "text", text: output }, { type: "file", uri: `file://${screenshotPath}`, mime: "image/png" }] }
            : { content: output };
        },
      });
      editor.add({
        ...workflowListExpertsTool,
        options: { codemode: false },
        execute: async (_input: unknown, context: ToolContext) => ({
          content: await listWorkflowExperts(await workspaceOf(context.sessionID), context.sessionID),
        }),
      });
      editor.add({
        ...workflowListCapabilitiesTool,
        options: { codemode: false },
        execute: async (_input: unknown, context: ToolContext) => ({
          content: await listWorkflowCapabilities(await workspaceOf(context.sessionID), context.sessionID),
        }),
      });
      editor.add({
        ...workflowValidateTool,
        options: { codemode: false },
        execute: async (input: ComposeWorkflowInput, context: ToolContext) => ({
          content: await validateComposedWorkflow(
            await workspaceOf(context.sessionID),
            context.sessionID,
            input,
          ),
        }),
      });
      editor.add({
        ...workflowSaveTool,
        options: { codemode: false },
        execute: async (
          input: ComposeWorkflowInput & { id?: string; expectedVersion?: number },
          context: ToolContext,
        ) => ({
          content: await saveComposedWorkflow(
            ctx,
            context,
            await workspaceOf(context.sessionID),
            input,
          ),
        }),
      });
      editor.add({
        ...workflowRunTool,
        options: { codemode: false },
        execute: async (input: ComposeWorkflowInput, context: ToolContext) => ({
          content: await runComposedWorkflow(
            ctx,
            context,
            await workspaceOf(context.sessionID),
            input,
          ),
        }),
      });
      editor.add({
        ...workflowInspectTool,
        options: { codemode: false },
        execute: async (input: { runId: string }, context: ToolContext) => ({
          content: await inspectWorkflowRun(
            await workspaceOf(context.sessionID),
            context.sessionID,
            input.runId,
          ),
        }),
      });
      editor.add({
        ...workflowPatchNodeTool,
        options: { codemode: false },
        execute: async (
          input: {
            definition: ComposeWorkflowInput;
            upsertNodes?: ComposeWorkflowNodeInput[];
            removeNodeIds?: string[];
            validate?: boolean;
          },
          context: ToolContext,
        ) => ({
          content: await patchComposedWorkflow(
            await workspaceOf(context.sessionID),
            context.sessionID,
            input,
          ),
        }),
      });
      editor.add({
        ...workflowControlTool,
        options: { codemode: false },
        execute: async (
          input: { runId: string; action: "pause" | "resume" | "retry"; nodeId?: string },
          context: ToolContext,
        ) => ({
          content: await controlWorkflowRun(
            ctx,
            context,
            await workspaceOf(context.sessionID),
            input,
          ),
        }),
      });
    });

    await ctx.session.hook("context", (event: any) => {
      if (event.agent === "model-validation" || event.agent === "model-tool-validation") return;
      event.system.push({ type: "text", text: ARTIFACT_PRESENTATION_SYSTEM });
      event.system.push({ type: "text", text: WORKFLOW_ORCHESTRATION_SYSTEM });
      event.system.push({ type: "text", text:
        "For formal research reports, load the research-report skill and use its checked report generation or publication operation before presenting the report. A standalone Markdown draft is not a published delivery. In the final answer, summarize the finding and key evidence gaps and link the verified public delivery files. Keep operational records and internal paths in workspace evidence. Ordinary answers and progress updates stay in chat.",
      });
    });
    await ctx.session.hook("context", (event: import("./model-policy").ModelContext) =>
      enforceModelPolicy(event, process.env.OPENCODE_CONFIG_DIR));

    // A shell command's session is known to the tool call, not to the shell it
    // creates (OpenCode sets OPENCODE_SESSION_ID only after this hook runs).
    // The tool call is the step just before, so it leaves the command and its
    // session here and the shell picks them up by command text. Two sessions
    // starting the identical command in the same instant could swap; that
    // costs a mislabelled audit line, never a command.
    const shellOrigins = new ShellOrigins();

    await ctx.tool.hook("execute.before", (event: any) => {
      applyBrowserLease(event.tool, event.input, event.sessionID);
      if (event.tool === "shell") shellOrigins.expect(event.input?.command, event.sessionID);
    });

    // `osd` reads OSD_ORIGIN_SESSION. A terminal the user opens has none.
    await ctx.shell.hook("create.before", (event: any) => {
      if (event.env) removeConfigCredentials(event.env);
      const session = shellOrigins.take(event.command);
      if (session && event.env) event.env.OSD_ORIGIN_SESSION = session;
    });
    return async () => {
      await scienceSkills.dispose();
      await scienceMcp.dispose();
      await cleanupAgentProfile();
    };
  },
});
