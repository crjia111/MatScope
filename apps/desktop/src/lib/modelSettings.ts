import { ModelSettingsClient, type ModelTestType, type ProviderInfo } from "@ai4s/sdk";
import { isTauri } from "./tauri";
import { gatewayOrigin, gatewayToken, isGatewayWeb, signedInAccount } from "./webMode";

export const MODEL_SETTINGS_CHANGED = "matscope:model-settings-changed";

export function emitModelSettingsChanged(): void {
  if (typeof window !== "undefined") {
    window.dispatchEvent(new CustomEvent(MODEL_SETTINGS_CHANGED));
  }
}

export interface ModelTestResult {
  status: "passed" | "failed";
  modelId: string;
  checkedAt: number;
  testType?: ModelTestType;
  error?: string | null;
}

let client: ModelSettingsClient | null | undefined;
let disabledModels: readonly string[] = [];
let disabledProviders: readonly string[] = [];
let providerSources: Record<string, "shared" | "overridden" | "custom" | "builtin"> = {};

async function gatewayRequest(path: string, method = "GET", body?: unknown): Promise<unknown> {
  const token = gatewayToken();
  const response = await fetch(`${gatewayOrigin()}/v1/model-settings${path}`, {
    method,
    headers: { ...(token ? { Authorization: `Bearer ${token}` } : {}), ...(body === undefined ? {} : { "Content-Type": "application/json" }) },
    ...(body === undefined ? {} : { body: JSON.stringify(body) }),
  });
  const value: unknown = await response.json();
  if (!response.ok) {
    const error = typeof value === "object" && value !== null && "error" in value && typeof value.error === "string" ? value.error : "Model settings request failed";
    throw new Error(error);
  }
  return value;
}

export function getModelSettingsClient(): ModelSettingsClient | null {
  // Account sessions cannot manage the desktop owner's global model configuration.
  if (isGatewayWeb && signedInAccount() !== null) return null;
  if (client !== undefined) return client;
  if (isGatewayWeb) {
    client = new ModelSettingsClient({ list: () => gatewayRequest(""), save: (input) => gatewayRequest("", "PATCH", input), discover: (input) => gatewayRequest("/discover", "POST", input) });
  } else if (isTauri) {
    const invoke = async (command: string, args?: Record<string, unknown>) => (await import("@tauri-apps/api/core")).invoke<unknown>(command, args);
    client = new ModelSettingsClient({ list: () => invoke("model_settings_list"), save: (input) => invoke("model_settings_save", { input }), discover: (input) => invoke("model_settings_discover", { input }) });
  } else client = null;
  return client;
}

export async function readDisabledModelKeys(): Promise<readonly string[]> {
  const settings = getModelSettingsClient();
  if (settings) {
    const snapshot = await settings.list();
    disabledModels = snapshot.disabledModels;
    disabledProviders = snapshot.disabledProviders;
    const nextSources: Record<string, "shared" | "overridden" | "custom" | "builtin"> = {};
    for (const provider of snapshot.providers) {
      nextSources[provider.id] = provider.source === "shared" || provider.source === "overridden"
        ? provider.source
        : provider.kind === "custom"
          ? "custom"
          : "builtin";
    }
    providerSources = nextSources;
  }
  else if (isGatewayWeb && signedInAccount() !== null) return [];
  return disabledModels;
}

/** Provider policy is loaded with model policy; no extra host request is needed. */
export function disabledProviderKeys(): readonly string[] { return disabledProviders; }

export function configuredProviderSources(): Readonly<Record<string, "shared" | "overridden" | "custom" | "builtin">> {
  return providerSources;
}

export function enrichSelectionProviders(
  providers: readonly ProviderInfo[],
  runtimeProviders: readonly ProviderInfo[],
): ProviderInfo[] {
  const policy = new Map<string, boolean | undefined>();
  for (const provider of runtimeProviders) {
    for (const model of provider.models) policy.set(`${provider.id}/${model.id}`, model.userEnabled);
  }
  const sources = configuredProviderSources();
  return providers.map((provider) => {
    const source = provider.source ?? sources[provider.id];
    return {
      ...provider,
      ...(source ? { source } : {}),
      models: provider.models.map((model) => ({
        ...model,
        userEnabled: policy.get(`${provider.id}/${model.id}`) ?? model.userEnabled,
      })),
    };
  });
}

/** Re-read host policy at admission so an already-open picker cannot bypass a change. */
export async function ensureModelEnabled(model: string): Promise<void> {
  if ((await readDisabledModelKeys()).includes(model)) throw new Error(`Model ${model} is disabled in Settings`);
  if (!(isGatewayWeb && signedInAccount() !== null) && disabledProviders.includes(model.split("/")[0])) throw new Error(`Provider ${model.split("/")[0]} is disabled in Settings`);
}

export async function refreshModelSelectionPolicy(): Promise<void> {
  await readDisabledModelKeys();
  const { useRuntimeStore } = await import("./runtime");
  await useRuntimeStore.getState().loadCatalog();
}

export async function testConfiguredModel(modelId: string, testType: ModelTestType = "connectivity"): Promise<ModelTestResult> {
  const value: unknown = isGatewayWeb
    ? await gatewayRequest("/test", "POST", { modelId, testType })
    : isTauri
      ? await (await import("@tauri-apps/api/core")).invoke("model_settings_test", { input: { modelId, testType } })
      : (() => { throw new Error("Model validation requires a connected desktop or Gateway"); })();
  if (typeof value !== "object" || value === null || !("status" in value) || (value.status !== "passed" && value.status !== "failed") || !("modelId" in value) || typeof value.modelId !== "string" || !("checkedAt" in value) || typeof value.checkedAt !== "number") throw new Error("Invalid model validation response");
  const error = "error" in value && typeof value.error === "string" ? value.error : null;
  const observedType = "testType" in value ? value.testType : testType;
  if (observedType !== "connectivity" && observedType !== "tools") throw new Error("Invalid model test type");
  return { status: value.status, modelId: value.modelId, checkedAt: value.checkedAt, testType: observedType, error };
}
