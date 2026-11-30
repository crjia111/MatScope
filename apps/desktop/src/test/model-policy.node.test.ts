// @vitest-environment node
import { mkdtemp, writeFile, rm } from "node:fs/promises";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { afterEach, expect, it } from "vitest";
import { enforceModelPolicy, type ModelContext } from "../../../../runtime/osd-plugin/model-policy";

const directories: string[] = [];
afterEach(async () => {
  for (const directory of directories.splice(0)) await rm(directory, { recursive: true, force: true });
});
async function configuration() {
  const directory = await mkdtemp(join(tmpdir(), "matscope-model-policy-"));
  directories.push(directory);
  return directory;
}
function context(agent: string): ModelContext {
  return { sessionID: crypto.randomUUID(), model: { providerID: "local", id: "fixture" }, agent, tools: { skill: {}, shell: {} }, options: { maxTokens: 2048 } };
}
it("enforces current model policy for native experts and delegated turns", async () => {
  const directory = await configuration();
  await enforceModelPolicy(context("materials-data"), directory);
  await writeFile(join(directory, "model-settings.json"), JSON.stringify({ schemaVersion: 1, disabledModels: ["local/fixture"] }));
  await expect(enforceModelPolicy(context("materials-data"), directory)).rejects.toThrow("disabled in Settings");
  await writeFile(join(directory, "model-settings.json"), JSON.stringify({ schemaVersion: 2, disabledModels: [] }));
  await expect(enforceModelPolicy(context("build"), directory)).rejects.toThrow("invalid");
});
it("removes all probe tools and bounds inference output without affecting experts", async () => {
  const probe = context("model-validation");
  await enforceModelPolicy(probe, undefined);
  expect(probe.tools).toEqual({});
  expect(probe.options.maxTokens).toBe(512);
  const toolProbe = context("model-tool-validation");
  toolProbe.tools.matscope_validation = {};
  await enforceModelPolicy(toolProbe, undefined);
  expect(Object.keys(toolProbe.tools)).toEqual(["matscope_validation"]);
  expect(toolProbe.options.maxTokens).toBe(1024);
  await enforceModelPolicy(toolProbe, undefined);
  await enforceModelPolicy(toolProbe, undefined);
  await expect(enforceModelPolicy(toolProbe, undefined)).rejects.toThrow("step limit");
  const expert = context("materials-data");
  await enforceModelPolicy(expert, undefined);
  expect(Object.keys(expert.tools)).toEqual(["skill", "shell"]);
  expect(expert.options.maxTokens).toBe(2048);
});
it("rejects all models of a removed built-in provider and allows an explicit restore", async () => {
  const directory = await configuration();
  await writeFile(join(directory, "model-settings.json"), JSON.stringify({ schemaVersion: 1, disabledModels: [], disabledProviders: ["local"] }));
  await expect(enforceModelPolicy(context("materials-data"), directory)).rejects.toThrow("Provider local is disabled");
  await writeFile(join(directory, "model-settings.json"), JSON.stringify({ schemaVersion: 1, disabledModels: [], disabledProviders: [] }));
  await expect(enforceModelPolicy(context("materials-data"), directory)).resolves.toBeUndefined();
});
