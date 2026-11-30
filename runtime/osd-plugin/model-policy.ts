import { readFile } from "node:fs/promises";
import { join } from "node:path";

/** The context boundary exposed by bundled OpenCode 2.2.5, before inference. */
export interface ModelContext {
  sessionID: string;
  model: { providerID: string; id: string };
  agent: string;
  tools: Record<string, unknown>;
  options: { maxTokens?: number };
}

const validationTurns = new Map<string, { count: number; startedAt: number }>();

function isMissing(error: unknown): boolean {
  return typeof error === "object" && error !== null && "code" in error && error.code === "ENOENT";
}

export async function enforceModelPolicy(event: ModelContext, configurationDirectory: string | undefined): Promise<void> {
  if (event.agent !== "model-tool-validation") delete event.tools.matscope_validation;
  if (configurationDirectory) {
    const source = await readFile(join(configurationDirectory, "model-settings.json"), "utf8").catch((error: unknown) => {
      if (isMissing(error)) return undefined;
      throw new Error("Cannot read the model selection policy. Check Settings before starting work.");
    });
    if (source !== undefined) {
      if (source.length > 1_000_000) throw new Error("Model selection policy is too large.");
      const policy: unknown = JSON.parse(source);
      if (typeof policy !== "object" || policy === null || !("schemaVersion" in policy) || policy.schemaVersion !== 1
        || !("disabledModels" in policy) || !Array.isArray(policy.disabledModels)
        || policy.disabledModels.some((model: unknown) => typeof model !== "string")) {
        throw new Error("Model selection policy is invalid. Check Settings before starting work.");
      }
      const disabledProviders = "disabledProviders" in policy ? policy.disabledProviders : [];
      if (!Array.isArray(disabledProviders) || disabledProviders.some((provider: unknown) => typeof provider !== "string")) {
        throw new Error("Provider selection policy is invalid. Check Settings before starting work.");
      }
      if (disabledProviders.includes(event.model.providerID)) throw new Error(`Provider ${event.model.providerID} is disabled in Settings.`);
      const key = `${event.model.providerID}/${event.model.id}`;
      if (policy.disabledModels.includes(key)) throw new Error(`Model ${key} is disabled in Settings.`);
    }
  }
  if (event.agent === "model-validation" || event.agent === "model-tool-validation") {
    // A wildcard deny still advertises the native skill tool in this version.
    // Remove every schema and enforce a small output budget before inference.
    const toolTest = event.agent === "model-tool-validation";
    const now = Date.now();
    for (const [session, turn] of validationTurns) if (now - turn.startedAt > 120_000) validationTurns.delete(session);
    const turn = validationTurns.get(event.sessionID) ?? { count: 0, startedAt: now };
    if (turn.count >= (toolTest ? 3 : 2)) throw new Error("Model validation reached its inference step limit.");
    if (validationTurns.size >= 2048 && !validationTurns.has(event.sessionID)) throw new Error("Too many model validation sessions.");
    turn.count += 1;
    validationTurns.set(event.sessionID, turn);
    for (const key of Object.keys(event.tools)) if (!toolTest || key !== "matscope_validation") delete event.tools[key];
    const limit = toolTest ? 1024 : 512;
    event.options.maxTokens = Math.min(event.options.maxTokens ?? limit, limit);
  }
}
