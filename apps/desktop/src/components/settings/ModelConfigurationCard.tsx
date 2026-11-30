import { useEffect, useMemo, useRef, useState, type FormEvent, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Code2, Cpu, Globe, Layers, Loader2, Pencil, Plus, RefreshCw, Search, Server, Trash2, Wrench, X } from "lucide-react";
import type {
  ConfiguredModelProvider,
  ModelCost,
  ModelCredentialChange,
  ModelDefinition,
  ModelProviderDefinition,
  ModelSettingsChange,
  ModelSettingsClient,
  ModelSettingsSnapshot,
  ModelTestType,
  ProviderInfo,
} from "@ai4s/sdk";
import { ConfirmDialog } from "@/components/ui/ConfirmDialog";
import { cn } from "@/lib/cn";
import { customProviderId } from "@/lib/customProviderId";
import { MODEL_SETTINGS_CHANGED } from "@/lib/modelSettings";
import { inputCls } from "./inputCls";
import { Section, Switch } from "./Section";

export interface ConfigurationModelTestResult {
  status: "passed" | "failed";
  modelId: string;
  checkedAt: number;
  testType?: ModelTestType;
  error?: string | null;
}

type Editor =
  | { kind: "provider"; provider: ConfiguredModelProvider | null }
  | { kind: "model"; providerId: string; model: ModelDefinition | null };

type Removal =
  | { kind: "deleteProvider"; providerId: string; label: string }
  | { kind: "deleteModel"; providerId: string; modelId: string; label: string }
  | { kind: "disableProvider"; providerId: string; label: string }
  | { kind: "disableModel"; model: string; label: string };

type ProviderBucket = "shared" | "custom" | "builtin";

type GroupLabelKey = "settings:modelConfig.groupCustom" | "settings:modelConfig.groupShared" | "settings:modelConfig.groupBuiltin";
type SdkPresetLabelKey = "providers.openaiCompatible" | "providers.anthropicCompatible";

const SDK_PRESETS: Array<{ value: string; labelKey?: SdkPresetLabelKey; fallbackLabel?: string }> = [
  { value: "@ai-sdk/openai-compatible", labelKey: "providers.openaiCompatible" },
  { value: "@ai-sdk/anthropic", labelKey: "providers.anthropicCompatible" },
  { value: "@ai-sdk/openai", fallbackLabel: "OpenAI (@ai-sdk/openai)" },
  { value: "@ai-sdk/google", fallbackLabel: "Google Gemini (@ai-sdk/google)" },
  { value: "@ai-sdk/deepseek", fallbackLabel: "DeepSeek (@ai-sdk/deepseek)" },
  { value: "@ai-sdk/openrouter", fallbackLabel: "OpenRouter (@ai-sdk/openrouter)" },
  { value: "@openrouter/ai-sdk-provider", fallbackLabel: "OpenRouter SDK (@openrouter/ai-sdk-provider)" },
  { value: "@ai-sdk/groq", fallbackLabel: "Groq (@ai-sdk/groq)" },
  { value: "@ai-sdk/xai", fallbackLabel: "xAI (@ai-sdk/xai)" },
];

const actionClass = "inline-flex shrink-0 items-center gap-1 rounded-input border border-border px-2 py-1 text-xs text-text hover:bg-surface-2 disabled:opacity-40";
const ENDPOINT_EXAMPLE = "https://example.com/v1";
const INPUT_FORMATS_EXAMPLE = "text, image, pdf";
const OUTPUT_FORMATS_EXAMPLE = "text";
const VARIANTS_EXAMPLE = '{"high": {}}';
const HEADERS_EXAMPLE = '{"HTTP-Referer": "https://matscope.local"}';
const OPTIONS_EXAMPLE = '{"temperature": 0.2}';
const CUSTOM_SDK_PLACEHOLDER = "@ai-sdk/...";
const CUSTOM_SDK_SENTINEL = "__custom__";
const TEST_TYPES: ModelTestType[] = ["connectivity", "tools"];

function removalChange(pending: Removal): ModelSettingsChange {
  if (pending.kind === "deleteProvider") return { kind: pending.kind, providerId: pending.providerId };
  if (pending.kind === "deleteModel") return { kind: pending.kind, providerId: pending.providerId, modelId: pending.modelId };
  if (pending.kind === "disableProvider") return { kind: "setProviderDisabled", providerId: pending.providerId, disabled: true };
  return { kind: "setDisabled", model: pending.model, disabled: true };
}

function isValidNpmPackage(npm: string): boolean {
  if (["@ai-sdk/openai-compatible", "@ai-sdk/openai", "@ai-sdk/anthropic", "@openrouter/ai-sdk-provider"].includes(npm)) {
    return true;
  }
  return /^@ai-sdk\/[a-z0-9-]+$/.test(npm);
}

function customEndpoint(provider: ConfiguredModelProvider | undefined): boolean {
  if (!provider) return false;
  return provider.kind === "custom" || (provider.kind === undefined && Boolean(provider.npm) && isValidNpmPackage(provider.npm));
}

function formatTokenCount(tokens: number): string {
  if (tokens >= 1_000_000) {
    const m = tokens / 1_000_000;
    return `${Number.isInteger(m) ? m : m.toFixed(1)}M`;
  }
  if (tokens >= 1_000) {
    const k = Math.round(tokens / 1_000);
    return `${k}K`;
  }
  return String(tokens);
}

function buildNativeProviderJson(provider: ConfiguredModelProvider | null): Record<string, unknown> {
  if (!provider) {
    return {
      name: "",
      npm: "@ai-sdk/openai-compatible",
      options: { baseURL: ENDPOINT_EXAMPLE },
      models: {},
    };
  }
  const options: Record<string, unknown> = {
    ...(provider.options ?? {}),
  };
  if (provider.baseURL) options.baseURL = provider.baseURL;
  if (provider.headers && Object.keys(provider.headers).length > 0) options.headers = provider.headers;
  if (provider.timeout !== undefined) options.timeout = provider.timeout;
  if (provider.setCacheKey !== undefined) options.setCacheKey = provider.setCacheKey;

  const models: Record<string, unknown> = {};
  for (const model of provider.models) {
    const entry: Record<string, unknown> = { name: model.name };
    if (model.context !== null && model.output !== null) {
      entry.limit = { context: model.context, output: model.output };
    }
    if (model.reasoning !== null) entry.reasoning = model.reasoning;
    if (model.toolcall !== undefined && model.toolcall !== null) entry.toolcall = model.toolcall;
    if (model.modalities) entry.modalities = model.modalities;
    if (model.cost) entry.cost = model.cost;
    if (model.variants) entry.variants = model.variants;
    if (model.options) entry.options = model.options;
    models[model.id] = entry;
  }

  const native: Record<string, unknown> = {
    name: provider.name,
    npm: provider.npm || "@ai-sdk/openai-compatible",
  };
  if (provider.env && provider.env.length > 0) native.env = provider.env;
  if (Object.keys(options).length > 0) native.options = options;
  if (Object.keys(models).length > 0) native.models = models;
  return native;
}

/** Definitions and user policy are host-owned; the catalog alone does not prove inference access. */
export function ModelConfigurationCard({ client, catalog, onChanged, onTest, revisionKey }: {
  client: ModelSettingsClient;
  catalog: ProviderInfo[];
  onChanged: (snapshot: ModelSettingsSnapshot) => Promise<void> | void;
  onTest?: (modelId: string, testType?: ModelTestType) => Promise<ConfigurationModelTestResult>;
  /** Reload when another settings action imports or changes the private profile. */
  revisionKey?: number;
}) {
  const { t } = useTranslation(["settings", "common"]);
  const [snapshot, setSnapshot] = useState<ModelSettingsSnapshot | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [editor, setEditor] = useState<Editor | null>(null);
  const [removal, setRemoval] = useState<Removal | null>(null);
  const [query, setQuery] = useState("");
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [checks, setChecks] = useState<Record<string, ConfigurationModelTestResult>>({});

  useEffect(() => {
    let active = true;
    setSnapshot(null);
    setError(null);
    void client.list().then((next) => { if (active) setSnapshot(next); }).catch((e: unknown) => {
      if (active) setError(e instanceof Error ? e.message : String(e));
    });
    const onExternalChange = () => {
      void client.list().then((next) => { if (active) setSnapshot(next); }).catch(() => {});
    };
    window.addEventListener(MODEL_SETTINGS_CHANGED, onExternalChange);
    return () => {
      active = false;
      window.removeEventListener(MODEL_SETTINGS_CHANGED, onExternalChange);
    };
  }, [client, revisionKey]);

  const groups = useMemo(() => {
    const map = new Map<string, {
      id: string;
      name: string;
      bucket: ProviderBucket;
      configured: ConfiguredModelProvider | undefined;
      models: Map<string, { id: string; name: string; definition?: ModelDefinition; editable: ModelDefinition; retired: boolean }>;
    }>();

    for (const provider of catalog) {
      map.set(provider.id, {
        id: provider.id,
        name: provider.name,
        bucket: "builtin",
        configured: undefined,
        models: new Map(provider.models.map((model) => [
          model.id,
          {
            id: model.id,
            name: model.name,
            retired: model.available === false,
            editable: {
              id: model.id,
              name: model.name,
              context: model.contextLimit && model.contextLimit > 0 ? model.contextLimit : null,
              output: null,
              reasoning: null,
              modalities: null,
              variants: null,
            },
          },
        ])),
      });
    }

    for (const provider of snapshot?.providers ?? []) {
      const isShared = provider.source === "shared" || provider.source === "overridden";
      const isCustom = customEndpoint(provider);
      const bucket: ProviderBucket = isShared ? "shared" : isCustom ? "custom" : "builtin";
      const existing = map.get(provider.id);
      const group = existing ?? { id: provider.id, name: provider.name, bucket, configured: provider, models: new Map() };
      group.configured = provider;
      group.bucket = bucket;
      if (provider.name && (isCustom || provider.name !== provider.id)) group.name = provider.name;
      for (const model of provider.models) {
        group.models.set(model.id, {
          id: model.id,
          name: model.name || model.id,
          definition: model,
          editable: model,
          retired: group.models.get(model.id)?.retired ?? false,
        });
      }
      map.set(provider.id, group);
    }

    const needle = query.trim().toLocaleLowerCase();
    return [...map.values()]
      .map((group) => {
        const allModels = [...group.models.values()];
        const providerMatches = needle && `${group.name} ${group.id}`.toLocaleLowerCase().includes(needle);
        const filteredModels = !needle || providerMatches
          ? allModels
          : allModels.filter((model) => `${model.name} ${model.id}`.toLocaleLowerCase().includes(needle));
        return { ...group, models: filteredModels };
      })
      .filter((group) => !needle || group.models.length > 0 || `${group.name} ${group.id}`.toLocaleLowerCase().includes(needle));
  }, [catalog, snapshot, query]);

  const activeGroups = useMemo(
    () => (snapshot ? groups.filter((group) => !snapshot.disabledProviders.includes(group.id)) : []),
    [groups, snapshot],
  );

  const groupedBuckets = useMemo(() => {
    const order: { bucket: ProviderBucket; labelKey: GroupLabelKey }[] = [
      { bucket: "custom", labelKey: "settings:modelConfig.groupCustom" },
      { bucket: "shared", labelKey: "settings:modelConfig.groupShared" },
      { bucket: "builtin", labelKey: "settings:modelConfig.groupBuiltin" },
    ];
    return order
      .map((section) => ({
        ...section,
        items: activeGroups.filter((group) => group.bucket === section.bucket),
      }))
      .filter((section) => section.items.length > 0);
  }, [activeGroups]);

  const orderedActiveGroups = useMemo(
    () => groupedBuckets.flatMap((section) => section.items),
    [groupedBuckets],
  );

  useEffect(() => {
    if (orderedActiveGroups.length === 0) {
      if (selectedId !== null) setSelectedId(null);
      return;
    }
    if (!selectedId || !orderedActiveGroups.some((group) => group.id === selectedId)) {
      setSelectedId(orderedActiveGroups[0].id);
    }
  }, [orderedActiveGroups, selectedId]);

  const selectedGroup = orderedActiveGroups.find((group) => group.id === selectedId) ?? orderedActiveGroups[0] ?? null;

  const refresh = async () => {
    setBusy("refresh"); setError(null);
    try { setSnapshot(await client.list()); setChecks({}); }
    catch (e) { setError(e instanceof Error ? e.message : String(e)); }
    finally { setBusy(null); }
  };

  const save = async (change: ModelSettingsChange, onSaved?: (next: ModelSettingsSnapshot) => void) => {
    if (!snapshot) throw new Error(t("settings:modelConfig.unavailable"));
    setBusy("save"); setError(null);
    try {
      const next = await client.save({ expectedRevision: snapshot.revision, change });
      setSnapshot(next); setChecks({});
      onSaved?.(next);
      setBusy(null);
      await onChanged(next);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
      throw e;
    } finally { setBusy(null); }
  };

  const usedBy = (key: string) => [...new Set((snapshot?.references ?? []).filter((reference) => reference.model === key).map((reference) => reference.kind === "default" ? t("settings:modelConfig.defaultBinding") : reference.id))];
  const setEnabled = (model: string, enabled: boolean) => { void save({ kind: "setDisabled", model, disabled: !enabled }).catch(() => {}); };
  const setShareLocal = (enabled: boolean) => { void save({ kind: "setShareLocalConfig", enabled }).catch(() => {}); };
  const syncSharedConfig = () => { void save({ kind: "syncShared" }).catch(() => {}); };
  const saveProvider = async (provider: ModelProviderDefinition, credential: ModelCredentialChange) => {
    await save({ kind: "saveProvider", provider, credential }, () => {
      setEditor(null);
      setSelectedId(provider.id);
    });
  };
  const saveNativeProviderJson = async (providerId: string, config: Record<string, unknown>, credential: ModelCredentialChange) => {
    await save({ kind: "saveNativeProviderJson", providerId, config, credential }, () => {
      setEditor(null);
      setSelectedId(providerId);
    });
  };
  const saveModel = async (providerId: string, model: ModelDefinition) => {
    await save({ kind: "saveModel", providerId, model }, () => {
      setEditor(null);
      setSelectedId(providerId);
    });
  };
  const saveModels = async (providerId: string, models: ModelDefinition[]) => {
    await save({ kind: "saveModels", providerId, models }, () => {
      setEditor(null);
      setSelectedId(providerId);
    });
  };

  const test = async (key: string, testType: ModelTestType) => {
    if (!onTest || busy) return;
    setBusy(`test:${key}:${testType}`); setError(null);
    try {
      const result = await onTest(key, testType);
      setChecks((previous) => ({ ...previous, [`${key}:${testType}`]: result }));
      setSnapshot(await client.list());
    }
    catch (e) { setError(e instanceof Error ? e.message : String(e)); }
    finally { setBusy(null); }
  };

  const sourceBadgeKey = (source?: ConfiguredModelProvider["source"]) => {
    if (source === "shared") return "settings:modelConfig.sourceShared";
    if (source === "overridden") return "settings:modelConfig.sourceOverridden";
    if (source === "custom") return "settings:modelConfig.sourceCustom";
    return null;
  };
  const hiddenProviders = snapshot?.hiddenSharedProviders ?? [];
  const hiddenModels = snapshot?.hiddenSharedModels ?? [];
  const hiddenCount = hiddenProviders.length + hiddenModels.length;

  return (
    <Section title={t("settings:modelConfig.title")} hint={t("settings:modelConfig.hint")} flush>
      <div className="flex flex-wrap items-center gap-2 border-b border-faint px-3 py-2.5">
        <div className="relative min-w-0 flex-1">
          <Search size={13} className="pointer-events-none absolute left-3 top-1/2 -mt-[6.5px] text-muted" />
          <input type="search" aria-label={t("settings:model.searchLabel")} value={query} onChange={(e) => setQuery(e.target.value)} placeholder={t("settings:model.searchPlaceholder")} className={inputCls("w-full pl-8 pr-8")} />
          {query && <button type="button" aria-label={t("settings:model.clearSearch")} onClick={() => setQuery("")} className="absolute right-2 top-1/2 -mt-3 rounded p-1 text-muted hover:text-text"><X size={13} /></button>}
        </div>
        <button type="button" className={actionClass} disabled={busy !== null} onClick={() => void refresh()} aria-label={t("settings:modelConfig.refresh")}><RefreshCw size={13} /></button>
        <button type="button" className="inline-flex shrink-0 items-center gap-1 rounded-input bg-accent px-2.5 py-1.5 text-xs font-medium text-white hover:opacity-90 disabled:opacity-40" disabled={!snapshot || busy !== null} onClick={() => setEditor({ kind: "provider", provider: null })}><Plus size={13} />{t("settings:modelConfig.addEndpoint")}</button>
      </div>
      {snapshot && snapshot.shareLocalConfig !== undefined && (
        <div className="flex flex-wrap items-center justify-between gap-2 border-b border-faint bg-surface-2/40 px-4 py-2.5 text-xs">
          <div className="min-w-0 flex-1">
            <div className="font-medium text-text">{t("settings:modelConfig.shareLocalConfig")}</div>
            <p className="text-[11px] text-muted">{t("settings:modelConfig.shareLocalConfigHint")}</p>
          </div>
          <div className="flex items-center gap-2">
            {snapshot.shareLocalConfig && (
              <button type="button" className={actionClass} disabled={busy !== null} onClick={syncSharedConfig}>
                <RefreshCw size={12} />{t("settings:modelConfig.syncShared")}
              </button>
            )}
            <Switch checked={snapshot.shareLocalConfig} disabled={busy !== null} label={t("settings:modelConfig.shareLocalConfig")} onChange={setShareLocal} />
          </div>
        </div>
      )}
      {error && <p role="alert" className="break-words border-b border-faint bg-error/5 px-4 py-2.5 text-xs text-error">{error}</p>}
      {!snapshot && !error && <p className="flex items-center gap-2 px-4 py-4 text-xs text-muted"><Loader2 size={13} className="animate-spin" />{t("settings:model.catalogLoading")}</p>}
      {snapshot?.applyState && snapshot.applyState !== "applied" && <p role="status" className="border-b border-faint bg-surface-2/30 px-4 py-2 text-xs text-muted">{t(snapshot.applyState === "busy" ? "settings:modelConfig.applyBusy" : snapshot.applyState === "failed" ? "settings:modelConfig.applyFailed" : "settings:modelConfig.applySaved")}</p>}

      {snapshot && orderedActiveGroups.length === 0 && (
        <div className="px-4 py-8 text-center text-xs text-muted">
          {query.trim() ? t("settings:model.noResults", { query: query.trim() }) : t("settings:model.noModels")}
        </div>
      )}

      {snapshot && orderedActiveGroups.length > 0 && (
        <div className="grid sm:grid-cols-[188px_minmax(0,1fr)]">
          <nav aria-label={t("settings:modelConfig.providerTree")} className="max-h-[34rem] overflow-y-auto border-b border-faint bg-surface-2/15 p-2 sm:border-b-0 sm:border-r sm:border-faint">
            {groupedBuckets.map((section, idx) => (
              <div key={section.bucket} className={cn(idx > 0 && "mt-3 border-t border-faint pt-2.5")}>
                <div className="flex items-center justify-between px-2 pb-1 text-[10px] font-semibold uppercase tracking-wide text-muted">
                  <span>{t(section.labelKey)}</span>
                  <span>{section.items.length}</span>
                </div>
                <div className="space-y-0.5">
                  {section.items.map((group) => {
                    const active = selectedGroup?.id === group.id;
                    return (
                      <button
                        key={group.id}
                        type="button"
                        aria-current={active ? "true" : undefined}
                        onClick={() => setSelectedId(group.id)}
                        className={cn(
                          "flex w-full items-center gap-1.5 rounded-input px-2.5 py-2 text-left text-xs transition-colors",
                          active ? "bg-accent/10 font-medium text-accent" : "text-text hover:bg-surface-2",
                        )}
                      >
                        {group.bucket === "shared" ? <Layers size={12} className="shrink-0 opacity-75" /> : group.bucket === "custom" ? <Server size={12} className="shrink-0 opacity-75" /> : <Cpu size={12} className="shrink-0 opacity-75" />}
                        <span className="min-w-0 flex-1 truncate">{group.name}</span>
                        <span className="shrink-0 text-[10px] tabular-nums text-muted">{group.models.length}</span>
                      </button>
                    );
                  })}
                </div>
              </div>
            ))}
          </nav>

          <div className="min-w-0">
            {!selectedGroup ? (
              <div className="px-4 py-8 text-center text-xs text-muted">{t("settings:modelConfig.selectProviderPrompt")}</div>
            ) : (
              (() => {
                const isCustom = customEndpoint(selectedGroup.configured);
                const providerEnabled = !snapshot.disabledProviders.includes(selectedGroup.id);
                const providerUsed = snapshot.references.some((reference) => reference.model.startsWith(`${selectedGroup.id}/`));
                const providerBadge = sourceBadgeKey(selectedGroup.configured?.source);
                const cfg = selectedGroup.configured;
                return (
                  <div>
                    <header className="border-b border-faint bg-surface-2/25 px-4 py-3">
                      <div className="flex flex-wrap items-start gap-2">
                        <div className="min-w-0 flex-1">
                          <div className="flex flex-wrap items-center gap-1.5">
                            <h3 className="text-sm font-semibold text-text">
                              {`${selectedGroup.name} (${selectedGroup.id})`}
                            </h3>
                            {providerBadge && <span className="rounded bg-accent/10 px-1.5 py-0.5 text-[10px] font-medium text-accent">{t(providerBadge)}</span>}
                            <span className="rounded bg-surface-2 px-1.5 py-0.5 text-[10px] text-muted">{t(isCustom ? "settings:modelConfig.customProvider" : "settings:modelConfig.builtinProvider")}</span>
                            {cfg?.npm && <span className="rounded bg-surface-2 px-1.5 py-0.5 font-mono text-[10px] text-muted">{cfg.npm}</span>}
                          </div>
                          <p className="mt-1 break-all text-[11px] text-muted">
                            {isCustom
                              ? cfg?.baseURL || t("settings:modelConfig.noBaseUrlHint")
                              : t("settings:modelConfig.builtinAdapterHint")}
                          </p>
                          {cfg && (cfg.env?.length || cfg.timeout || cfg.headers || cfg.hasCredential) && (
                            <div className="mt-1.5 flex flex-wrap items-center gap-1.5 text-[10px] text-muted">
                              {cfg.hasCredential && <span className="inline-flex items-center gap-1 rounded bg-surface-2 px-1.5 py-0.5 text-text">{t("settings:modelConfig.apiKeySaved")}</span>}
                              {cfg.env && cfg.env.length > 0 && <span className="inline-flex items-center gap-1 rounded bg-surface-2 px-1.5 py-0.5 font-mono">{`env: ${cfg.env.join(", ")}`}</span>}
                              {cfg.timeout !== undefined && <span className="inline-flex items-center gap-1 rounded bg-surface-2 px-1.5 py-0.5 font-mono">{`${cfg.timeout}ms`}</span>}
                              {cfg.headers && Object.keys(cfg.headers).length > 0 && <span className="inline-flex items-center gap-1 rounded bg-surface-2 px-1.5 py-0.5"><Globe size={10} />{`headers (${Object.keys(cfg.headers).length})`}</span>}
                            </div>
                          )}
                        </div>
                        <div className="flex flex-wrap items-center gap-1.5">
                          {isCustom && (
                            <button type="button" className={actionClass} disabled={busy !== null} onClick={() => setEditor({ kind: "provider", provider: cfg ?? null })}>
                              <Pencil size={12} />{t("settings:modelConfig.editEndpoint")}
                            </button>
                          )}
                          <button type="button" className={actionClass} disabled={busy !== null} onClick={() => setEditor({ kind: "model", providerId: selectedGroup.id, model: null })}>
                            <Plus size={12} />{t("settings:modelConfig.addModel")}
                          </button>
                          {isCustom ? (
                            <button type="button" className={actionClass} disabled={busy !== null || providerUsed} title={providerUsed ? t("settings:modelConfig.deleteInUse") : undefined} aria-label={t("settings:modelConfig.removeEndpoint", { name: selectedGroup.name })} onClick={() => setRemoval({ kind: "deleteProvider", providerId: selectedGroup.id, label: selectedGroup.name })}>
                              <Trash2 size={12} />
                            </button>
                          ) : providerEnabled ? (
                            <button type="button" className={actionClass} disabled={busy !== null} aria-label={t("settings:modelConfig.removeProvider", { name: selectedGroup.name })} onClick={() => setRemoval({ kind: "disableProvider", providerId: selectedGroup.id, label: selectedGroup.name })}>
                              <Trash2 size={12} />{t("common:actions.remove")}
                            </button>
                          ) : (
                            <button type="button" className={actionClass} disabled={busy !== null} onClick={() => void save({ kind: "setProviderDisabled", providerId: selectedGroup.id, disabled: false }).catch(() => {})}>
                              {t("settings:modelConfig.restoreProvider")}
                            </button>
                          )}
                        </div>
                      </div>
                    </header>

                    <div className="max-h-[29rem] divide-y divide-faint overflow-y-auto">
                      {selectedGroup.models.length === 0 ? (
                        <div className="px-4 py-8 text-center text-xs text-muted">
                          {t("settings:modelConfig.noModelsInProvider")}
                        </div>
                      ) : selectedGroup.models.map((model) => {
                        const key = `${selectedGroup.id}/${model.id}`;
                        const enabled = providerEnabled && !snapshot.disabledModels.includes(key);
                        const references = usedBy(key);
                        const observations = TEST_TYPES.map((testType) => ({
                          testType,
                          scope: t(testType === "connectivity" ? "settings:modelConfig.connectivityScope" : "settings:modelConfig.toolsScope"),
                          check: snapshot.modelTests.find((observation) => observation.modelId === key && observation.testType === testType) ?? checks[`${key}:${testType}`],
                        })).filter((item) => Boolean(item.check));
                        const def = model.definition ?? model.editable;
                        return (
                          <div key={key} className="space-y-2 px-4 py-2.5 transition-colors hover:bg-surface-2/35">
                            <div className="flex items-center justify-between gap-3">
                              <div className="flex min-w-0 flex-wrap items-center gap-1.5">
                                <span className="truncate text-[13px] font-medium text-text">{model.name}</span>
                                <span className="rounded bg-surface-2 px-1.5 py-0.5 text-[10px] text-muted">
                                  {t(model.definition ? (isCustom ? "settings:modelConfig.configured" : "settings:modelConfig.modelOverride") : "settings:modelConfig.catalog")}
                                </span>
                                {sourceBadgeKey(model.definition?.source) && (
                                  <span className="rounded bg-surface-2 px-1.5 py-0.5 text-[10px] text-muted">{t(sourceBadgeKey(model.definition?.source)!)}</span>
                                )}
                                {def.context !== null && (
                                  <span className="rounded bg-surface-2 px-1.5 py-0.5 font-mono text-[10px] text-muted">
                                    {formatTokenCount(def.context)}{def.output !== null ? ` / ${formatTokenCount(def.output)}` : ""}
                                  </span>
                                )}
                                {def.reasoning === true && <span className="rounded bg-surface-2 px-1.5 py-0.5 text-[10px] text-muted">{t("settings:modelConfig.reasoning")}</span>}
                                {def.toolcall === true && <span className="inline-flex items-center gap-0.5 rounded bg-surface-2 px-1.5 py-0.5 text-[10px] text-muted"><Wrench size={9} />{t("settings:modelConfig.toolcall")}</span>}
                                {model.retired && <span className="rounded bg-warn/15 px-1.5 py-0.5 text-[10px] text-warn">{t("settings:modelConfig.retired")}</span>}
                                {references.length > 0 && <span className="truncate rounded bg-accent/10 px-1.5 py-0.5 text-[10px] text-accent">{references.join(", ")}</span>}
                              </div>
                              <div className="shrink-0">
                                <Switch checked={enabled} disabled={busy !== null || !providerEnabled} label={t("settings:modelConfig.enabledFor", { model: model.name })} onChange={(value) => setEnabled(key, value)} />
                              </div>
                            </div>
                            <div className="flex flex-wrap items-center justify-between gap-2">
                              <div className="min-w-0 truncate font-mono text-[11px] text-muted">{model.id}</div>
                              <div className="flex shrink-0 flex-wrap items-center gap-1.5">
                                {onTest && TEST_TYPES.map((testType) => (
                                  <button key={testType} type="button" className={actionClass} disabled={busy !== null || !enabled || model.retired} title={t(testType === "connectivity" ? "settings:modelConfig.testHint" : "settings:modelConfig.testToolsHint")} onClick={() => void test(key, testType)}>
                                    {busy === `test:${key}:${testType}` ? <Loader2 size={11} className="animate-spin" /> : null}
                                    {t(testType === "connectivity" ? "settings:modelConfig.test" : "settings:modelConfig.testTools")}
                                  </button>
                                ))}
                                <button type="button" className={actionClass} disabled={busy !== null} aria-label={t("settings:modelConfig.editModelNamed", { name: model.name })} onClick={() => setEditor({ kind: "model", providerId: selectedGroup.id, model: model.editable })}><Pencil size={12} /></button>
                                <button type="button" className={actionClass} disabled={busy !== null || (isCustom ? references.length > 0 : !enabled)} title={isCustom && references.length ? t("settings:modelConfig.deleteInUse") : undefined} aria-label={t("settings:modelConfig.removeModel", { name: model.name })} onClick={() => setRemoval(isCustom ? { kind: "deleteModel", providerId: selectedGroup.id, modelId: model.id, label: model.name } : { kind: "disableModel", model: key, label: model.name })}><Trash2 size={12} /></button>
                              </div>
                            </div>
                            {observations.length > 0 && (
                              <div className="flex flex-wrap gap-x-4 gap-y-1 text-[10px] text-muted">
                                {observations.map(({ testType, scope, check }) => (
                                  <div key={testType}>
                                    <span className={check?.status === "failed" ? "text-error" : check?.status === "passed" ? "text-text" : undefined}>
                                      {scope}: {t(check!.status === "passed" ? "settings:modelConfig.passed" : check!.status === "stale" ? "settings:modelConfig.stale" : "settings:modelConfig.failed")}
                                    </span>
                                    <time className="ml-1.5 opacity-80" dateTime={new Date(check!.checkedAt).toISOString()}>{new Date(check!.checkedAt).toLocaleString()}</time>
                                    {check!.error && <p className="mt-0.5 break-words text-xs text-error">{check!.error}</p>}
                                  </div>
                                ))}
                              </div>
                            )}
                          </div>
                        );
                      })}
                    </div>
                  </div>
                );
              })()
            )}
          </div>
        </div>
      )}

      {snapshot && hiddenCount > 0 && <details className="border-t border-faint">
        <summary className="cursor-pointer px-4 py-3 text-xs font-medium text-muted">{t("settings:modelConfig.hiddenShared", { count: hiddenCount })}</summary>
        <p className="px-4 pb-2 text-[11px] text-muted">{t("settings:modelConfig.hiddenSharedHint")}</p>
        {hiddenProviders.map((id) => <div key={`hp:${id}`} className="flex items-center gap-2 px-4 py-2">
          <span className="min-w-0 flex-1 break-all font-mono text-xs">{id}</span>
          <button type="button" className={actionClass} disabled={busy !== null} onClick={() => void save({ kind: "restoreSharedProvider", providerId: id }).catch(() => {})}>{t("settings:modelConfig.restoreShared")}</button>
        </div>)}
        {hiddenModels.map((key) => {
          const idx = key.indexOf("/");
          const providerId = idx >= 0 ? key.slice(0, idx) : "";
          const modelId = idx >= 0 ? key.slice(idx + 1) : "";
          return <div key={`hm:${key}`} className="flex items-center gap-2 px-4 py-2">
            <span className="min-w-0 flex-1 break-all font-mono text-xs">{key}</span>
            <button type="button" className={actionClass} disabled={busy !== null || !providerId || !modelId} onClick={() => void save({ kind: "restoreSharedModel", providerId, modelId }).catch(() => {})}>{t("settings:modelConfig.restoreShared")}</button>
          </div>;
        })}
      </details>}
      {snapshot && snapshot.disabledProviders.length > 0 && <details className="border-t border-faint">
        <summary className="cursor-pointer px-4 py-3 text-xs font-medium text-muted">{t("settings:modelConfig.removedProviders", { count: snapshot.disabledProviders.length })}</summary>
        <p className="px-4 pb-2 text-[11px] text-muted">{t("settings:modelConfig.removedProvidersHint")}</p>
        {snapshot.disabledProviders.map((id) => <div key={id} className="flex items-center gap-2 px-4 py-2">
          <span className="min-w-0 flex-1 break-all text-xs">{groups.find((group) => group.id === id)?.name ?? id}</span>
          <button type="button" className={actionClass} disabled={busy !== null} onClick={() => void save({ kind: "setProviderDisabled", providerId: id, disabled: false }).catch(() => {})}>{t("settings:modelConfig.restoreProvider")}</button>
        </div>)}
      </details>}

      {editor?.kind === "provider" && snapshot && (
        <ProviderEditor
          initial={editor.provider}
          ids={groups.map((group) => group.id)}
          busy={busy !== null}
          onClose={() => setEditor(null)}
          onSave={saveProvider}
          onSaveNativeJson={saveNativeProviderJson}
        />
      )}
      {editor?.kind === "model" && snapshot && (
        <ModelEditor
          initial={editor.model}
          provider={snapshot.providers.find((p) => p.id === editor.providerId)}
          client={client}
          busy={busy !== null}
          onClose={() => setEditor(null)}
          onSave={(model) => saveModel(editor.providerId, model)}
          onSaveBatch={(models) => saveModels(editor.providerId, models)}
        />
      )}
      {removal && (
        <ConfirmDialog
          title={t("common:actions.remove")}
          body={t(removal.kind === "disableProvider" || removal.kind === "disableModel" ? "settings:modelConfig.disableConfirm" : "settings:modelConfig.deleteConfirm", { name: removal.label })}
          confirmLabel={t("common:actions.remove")}
          onCancel={() => setRemoval(null)}
          onConfirm={() => {
            const pending = removal;
            setRemoval(null);
            void save(removalChange(pending)).catch(() => {});
          }}
        />
      )}
    </Section>
  );
}

function EditorFrame({ title, busy, onClose, onSubmit, children }: { title: string; busy: boolean; onClose: () => void; onSubmit: (event: FormEvent<HTMLFormElement>) => void; children: ReactNode }) {
  const { t } = useTranslation("common");
  const ref = useRef<HTMLFormElement>(null);
  useEffect(() => {
    const handle = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !busy) onClose();
      if (event.key !== "Tab") return;
      const controls = [...(ref.current?.querySelectorAll<HTMLElement>('input:not(:disabled),select:not(:disabled),textarea:not(:disabled),button:not(:disabled)') ?? [])];
      const first = controls[0]; const last = controls[controls.length - 1];
      if (event.shiftKey && document.activeElement === first) { event.preventDefault(); last?.focus(); }
      else if (!event.shiftKey && document.activeElement === last) { event.preventDefault(); first?.focus(); }
    };
    document.addEventListener("keydown", handle);
    return () => document.removeEventListener("keydown", handle);
  }, [busy, onClose]);
  return <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/30 p-3" role="presentation">
    <form ref={ref} onSubmit={onSubmit} role="dialog" aria-modal="true" aria-label={title} className="flex max-h-full w-[600px] min-w-0 max-w-full flex-col overflow-hidden rounded-card border border-border bg-surface shadow-card">
      <header className="flex items-center gap-2 border-b border-faint px-4 py-3"><h3 className="min-w-0 flex-1 text-sm font-medium">{title}</h3><button type="button" className={actionClass} onClick={onClose} disabled={busy} aria-label={t("actions.cancel")}><X size={14} /></button></header>
      <div className="min-h-0 space-y-3 overflow-y-auto p-4">{children}</div>
      <footer className="flex justify-end gap-2 border-t border-faint px-4 py-3"><button type="button" className={actionClass} onClick={onClose} disabled={busy}>{t("actions.cancel")}</button><button type="submit" disabled={busy} className="inline-flex items-center gap-1 rounded-input bg-accent px-3 py-1.5 text-xs font-medium text-white disabled:opacity-40">{busy && <Loader2 size={12} className="animate-spin" />}{t("actions.save")}</button></footer>
    </form>
  </div>;
}

function Field({ label, children }: { label: string; children: ReactNode }) {
  return <label className="block space-y-1"><span className="block text-xs font-medium text-text">{label}</span>{children}</label>;
}

function ProviderEditor({ initial, ids, busy, onSave, onSaveNativeJson, onClose }: {
  initial: ConfiguredModelProvider | null;
  ids: string[];
  busy: boolean;
  onClose: () => void;
  onSave: (provider: ModelProviderDefinition, credential: ModelCredentialChange) => Promise<void>;
  onSaveNativeJson: (providerId: string, config: Record<string, unknown>, credential: ModelCredentialChange) => Promise<void>;
}) {
  const { t } = useTranslation("settings");
  const initialNpm = initial?.npm || "@ai-sdk/openai-compatible";
  const initialInPresets = SDK_PRESETS.some((item) => item.value === initialNpm);
  const [mode, setMode] = useState<"form" | "json">("form");
  const [name, setName] = useState(initial?.name ?? "");
  const [providerId, setProviderId] = useState(initial?.id ?? "");
  const [baseURL, setBaseURL] = useState(initial?.baseURL ?? "");
  const [npmPreset, setNpmPreset] = useState(initialInPresets ? initialNpm : CUSTOM_SDK_SENTINEL);
  const [customNpm, setCustomNpm] = useState(initialInPresets ? "" : initialNpm);
  const [envText, setEnvText] = useState(initial?.env?.join(", ") ?? "");
  const [timeoutText, setTimeoutText] = useState(initial?.timeout !== undefined ? String(initial.timeout) : "");
  const [cacheKeyMode, setCacheKeyMode] = useState<"default" | "true" | "false">(
    initial?.setCacheKey === true ? "true" : initial?.setCacheKey === false ? "false" : "default",
  );
  const [headersJson, setHeadersJson] = useState(initial?.headers ? JSON.stringify(initial.headers, null, 2) : "");
  const [extraOptionsJson, setExtraOptionsJson] = useState(initial?.options ? JSON.stringify(initial.options, null, 2) : "");
  const [nativeJsonText, setNativeJsonText] = useState(() => JSON.stringify(buildNativeProviderJson(initial), null, 2));
  const [credentialMode, setCredentialMode] = useState<ModelCredentialChange["kind"]>(initial ? "keep" : "replace");
  const [key, setKey] = useState("");
  const [error, setError] = useState<string | null>(null);

  const id = providerId.trim() || customProviderId(name);
  const npm = npmPreset === CUSTOM_SDK_SENTINEL ? customNpm.trim() : npmPreset;

  const switchMode = (nextMode: "form" | "json") => {
    setError(null);
    if (nextMode === "json" && mode === "form") {
      try {
        const draftOptions: Record<string, unknown> = extraOptionsJson.trim() ? parseJsonRecord(extraOptionsJson, "Extra options") : {};
        if (baseURL.trim()) draftOptions.baseURL = baseURL.trim();
        if (headersJson.trim()) draftOptions.headers = parseJsonRecord(headersJson, "Headers");
        if (timeoutText.trim()) draftOptions.timeout = Number(timeoutText);
        if (cacheKeyMode !== "default") draftOptions.setCacheKey = cacheKeyMode === "true";
        const envList = envText.split(",").map((s) => s.trim()).filter(Boolean);
        const draft: Record<string, unknown> = {
          name: name.trim() || id,
          npm: npm || "@ai-sdk/openai-compatible",
          ...(envList.length > 0 ? { env: envList } : {}),
          ...(Object.keys(draftOptions).length > 0 ? { options: draftOptions } : {}),
        };
        if (initial?.models.length) {
          draft.models = buildNativeProviderJson(initial).models;
        }
        setNativeJsonText(JSON.stringify(draft, null, 2));
      } catch {
        // Keep last JSON draft if form advanced fields were mid-edit.
      }
    }
    setMode(nextMode);
  };

  const formatJson = () => {
    setError(null);
    try {
      const parsed: unknown = JSON.parse(nativeJsonText);
      if (!isRecord(parsed)) throw new Error("Native config must be a JSON object");
      setNativeJsonText(JSON.stringify(parsed, null, 2));
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
  };

  const resolveCredential = (): ModelCredentialChange => {
    const cred: ModelCredentialChange = initial === null
      ? (key.trim() ? { kind: "replace", value: key.trim() } : { kind: "keep" })
      : credentialMode === "replace"
        ? { kind: "replace", value: key.trim() }
        : { kind: credentialMode };
    if (initial !== null && cred.kind === "replace" && !cred.value) throw new Error(t("modelConfig.keyRequired"));
    return cred;
  };

  const submit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault(); setError(null);
    if (!initial && !/^[A-Za-z0-9._:-]+$/.test(id)) {
      setError(t("modelConfig.providerIdInvalidAscii"));
      return;
    }
    try {
      const credential = resolveCredential();
      if (mode === "json") {
        if (!id || !/^[\p{L}\p{N}._:-]+$/u.test(id) || (!initial && ids.includes(id))) {
          setError(t("modelConfig.providerInvalid"));
          return;
        }
        const parsed: unknown = JSON.parse(nativeJsonText);
        if (!isRecord(parsed)) throw new Error("Native config must be a JSON object");
        await onSaveNativeJson(id, parsed, credential);
        setKey("");
        return;
      }

      if (!name.trim() || !id || !/^[\p{L}\p{N}._:-]+$/u.test(id) || (!initial && ids.includes(id))) {
        setError(t("modelConfig.providerInvalid"));
        return;
      }
      if (!npm || !isValidNpmPackage(npm)) {
        setError("Enter a valid @ai-sdk/* package name");
        return;
      }
      if (baseURL.trim() || npm === "@ai-sdk/openai-compatible") {
        const url = new URL(baseURL.trim());
        if (!["http:", "https:"].includes(url.protocol) || url.username || url.password || url.search || url.hash) {
          throw new Error(t("modelConfig.urlInvalid"));
        }
      }
      const env = envText.split(",").map((s) => s.trim()).filter(Boolean);
      let headers: Record<string, string> | undefined;
      if (headersJson.trim()) {
        const parsed = parseJsonRecord(headersJson, "Headers");
        headers = {};
        for (const [hk, hv] of Object.entries(parsed)) {
          if (typeof hv !== "string") throw new Error("Header values must be strings");
          headers[hk] = hv;
        }
      }
      let timeout: number | undefined;
      if (timeoutText.trim()) {
        const n = Number(timeoutText);
        if (!Number.isSafeInteger(n) || n <= 0) throw new Error("Timeout must be a positive whole number of milliseconds");
        timeout = n;
      }
      const extraOptions = extraOptionsJson.trim() ? parseJsonRecord(extraOptionsJson, "Extra options") : undefined;

      const providerPayload: ModelProviderDefinition = {
        id,
        name: name.trim(),
        npm,
        baseURL: baseURL.trim(),
        ...(headers && Object.keys(headers).length > 0 ? { headers } : {}),
        ...(timeout !== undefined ? { timeout } : {}),
        ...(cacheKeyMode !== "default" ? { setCacheKey: cacheKeyMode === "true" } : {}),
        ...(env.length > 0 ? { env } : {}),
        ...(extraOptions && Object.keys(extraOptions).length > 0 ? { options: extraOptions } : {}),
      };
      await onSave(providerPayload, credential);
      setKey("");
    } catch (e) { setError(e instanceof Error ? e.message : String(e)); }
  };

  return (
    <EditorFrame title={t(initial ? "modelConfig.editEndpoint" : "modelConfig.addEndpoint")} busy={busy} onClose={onClose} onSubmit={(event) => void submit(event)}>
      <div role="tablist" className="flex items-center gap-1 rounded-input border border-faint bg-surface-2/40 p-1">
        <button type="button" role="tab" aria-selected={mode === "form"} onClick={() => switchMode("form")} className={cn("flex-1 rounded px-2.5 py-1 text-xs font-medium transition-colors", mode === "form" ? "bg-surface text-text shadow-sm" : "text-muted hover:text-text")}>
          {t("modelConfig.editorTabForm")}
        </button>
        <button type="button" role="tab" aria-selected={mode === "json"} onClick={() => switchMode("json")} className={cn("inline-flex flex-1 items-center justify-center gap-1.5 rounded px-2.5 py-1 text-xs font-medium transition-colors", mode === "json" ? "bg-surface text-text shadow-sm" : "text-muted hover:text-text")}>
          <Code2 size={12} />{t("modelConfig.editorTabJson")}
        </button>
      </div>

      {mode === "form" ? (
        <>
          <Field label={t("providers.fieldName")}><input autoFocus value={name} onChange={(e) => setName(e.target.value)} className={inputCls("w-full")} /></Field>
          <Field label={t("modelConfig.providerId")}><input value={providerId} disabled={initial !== null} onChange={(e) => setProviderId(e.target.value)} placeholder={customProviderId(name)} className={inputCls("w-full font-mono")} /></Field>
          <p className="text-[11px] text-muted">{t("modelConfig.providerIdHint")}</p>
          <Field label={t("providers.fieldApiStyle")}>
            <select value={npmPreset} onChange={(e) => setNpmPreset(e.target.value)} className={inputCls("w-full")}>
              {SDK_PRESETS.map((preset) => (
                <option key={preset.value} value={preset.value}>
                  {preset.labelKey ? t(preset.labelKey) : preset.fallbackLabel}
                </option>
              ))}
              <option value={CUSTOM_SDK_SENTINEL}>{t("modelConfig.customSdkPackage")}</option>
            </select>
          </Field>
          {npmPreset === CUSTOM_SDK_SENTINEL && (
            <Field label={t("modelConfig.customSdkPackage")}>
              <input value={customNpm} onChange={(e) => setCustomNpm(e.target.value)} placeholder={CUSTOM_SDK_PLACEHOLDER} className={inputCls("w-full font-mono")} />
            </Field>
          )}
          <Field label={t("providers.fieldBaseUrl")}><input value={baseURL} onChange={(e) => setBaseURL(e.target.value)} className={inputCls("w-full")} placeholder={ENDPOINT_EXAMPLE} /></Field>
          <details>
            <summary className="cursor-pointer text-xs text-muted">{t("modelConfig.nativeOptions")}</summary>
            <div className="mt-3 space-y-3 rounded border border-faint bg-surface-2/20 p-3">
              <Field label={t("modelConfig.envVars")}><input value={envText} onChange={(e) => setEnvText(e.target.value)} placeholder="OPENAI_API_KEY" className={inputCls("w-full font-mono text-xs")} /></Field>
              <div className="grid gap-3 sm:grid-cols-2">
                <Field label={t("modelConfig.timeoutMs")}><input type="number" min="1" step="1" value={timeoutText} onChange={(e) => setTimeoutText(e.target.value)} placeholder="60000" className={inputCls("w-full")} /></Field>
                <Field label={t("modelConfig.cacheKey")}>
                  <select value={cacheKeyMode} onChange={(e) => setCacheKeyMode(e.target.value as "default" | "true" | "false")} className={inputCls("w-full")}>
                    <option value="default">{t("modelConfig.cacheKeyDefault")}</option>
                    <option value="true">{t("modelConfig.supported")}</option>
                    <option value="false">{t("modelConfig.unsupported")}</option>
                  </select>
                </Field>
              </div>
              <Field label={t("modelConfig.headersJson")}><textarea rows={2} value={headersJson} onChange={(e) => setHeadersJson(e.target.value)} placeholder={HEADERS_EXAMPLE} className={inputCls("w-full font-mono text-xs")} /></Field>
              <Field label={t("modelConfig.extraOptionsJson")}><textarea rows={2} value={extraOptionsJson} onChange={(e) => setExtraOptionsJson(e.target.value)} placeholder={OPTIONS_EXAMPLE} className={inputCls("w-full font-mono text-xs")} /></Field>
            </div>
          </details>
        </>
      ) : (
        <div className="space-y-2.5">
          <Field label={t("modelConfig.providerId")}><input value={providerId} disabled={initial !== null} onChange={(e) => setProviderId(e.target.value)} placeholder={customProviderId(name)} className={inputCls("w-full font-mono")} /></Field>
          <p className="text-[11px] text-muted">{t("modelConfig.nativeJsonHint")}</p>
          <div className="flex justify-end">
            <button type="button" className={actionClass} onClick={formatJson}>{t("modelConfig.formatJson")}</button>
          </div>
          <textarea
            aria-label={t("modelConfig.editorTabJson")}
            rows={12}
            value={nativeJsonText}
            onChange={(e) => setNativeJsonText(e.target.value)}
            className={inputCls("w-full font-mono text-xs leading-relaxed")}
          />
        </div>
      )}

      {initial !== null && <p className="text-xs text-muted">{t(initial.hasCredential ? "modelConfig.apiKeySaved" : "modelConfig.apiKeyAbsent")}</p>}
      {initial !== null && (
        <Field label={t("providers.fieldApiKey")}>
          <select value={credentialMode} onChange={(e) => { const value = e.target.value; if (value === "keep" || value === "replace" || value === "clear") { setCredentialMode(value); setKey(""); } }} className={inputCls("w-full")}>
            <option value="keep">{t("modelConfig.keepKey")}</option>
            <option value="replace">{t("modelConfig.replaceKey")}</option>
            <option value="clear">{t("modelConfig.clearKey")}</option>
          </select>
        </Field>
      )}
      {(initial === null || credentialMode === "replace") && (
        <Field label={t("providers.fieldApiKey")}>
          <input type="password" value={key} onChange={(e) => setKey(e.target.value)} placeholder={initial === null ? t("modelConfig.apiKeyOptionalPlaceholder") : undefined} autoComplete="new-password" className={inputCls("w-full")} />
        </Field>
      )}
      {error && <p role="alert" className="break-words text-xs text-error">{error}</p>}
    </EditorFrame>
  );
}

function isRecord(value: unknown): value is Record<string, unknown> { return typeof value === "object" && value !== null && !Array.isArray(value); }

function parseJsonRecord(raw: string, label: string): Record<string, unknown> {
  const parsed: unknown = JSON.parse(raw);
  if (!isRecord(parsed)) throw new Error(`${label} must be a JSON object`);
  return parsed;
}

/** Blank metadata is unknown. It must never become a guessed provider capability. */
export function parseModelEditor(input: {
  id: string;
  name: string;
  context: string;
  output: string;
  reasoning: string;
  inputFormats: string;
  outputFormats: string;
  variants: string;
  toolcall?: string;
  costInput?: string;
  costOutput?: string;
  costCacheRead?: string;
  costCacheWrite?: string;
  options?: string;
}): ModelDefinition {
  const limit = (value: string) => {
    if (!value.trim()) return null;
    const number = Number(value);
    if (!Number.isSafeInteger(number) || number <= 0) throw new Error("Model limits must be positive whole numbers");
    return number;
  };
  const optionalPrice = (value: string | undefined) => {
    if (!value || !value.trim()) return undefined;
    const n = Number(value);
    if (!Number.isFinite(n) || n < 0) throw new Error("Model costs must be non-negative numbers");
    return n;
  };
  const formats = (value: string) => [...new Set(value.split(",").map((item) => item.trim()).filter(Boolean))];
  let variants: ModelDefinition["variants"] = null;
  if (input.variants.trim()) {
    const parsed = parseJsonRecord(input.variants, "Reasoning variants");
    variants = {};
    for (const [id, options] of Object.entries(parsed)) {
      if (!isRecord(options)) throw new Error("Reasoning variants must be a JSON object of option objects");
      variants[id] = options;
    }
  }
  const cost: ModelCost = {};
  const ci = optionalPrice(input.costInput);
  const co = optionalPrice(input.costOutput);
  const ccr = optionalPrice(input.costCacheRead);
  const ccw = optionalPrice(input.costCacheWrite);
  if (ci !== undefined) cost.input = ci;
  if (co !== undefined) cost.output = co;
  if (ccr !== undefined) cost.cache_read = ccr;
  if (ccw !== undefined) cost.cache_write = ccw;

  const modelOptions = input.options?.trim() ? parseJsonRecord(input.options, "Model options") : undefined;
  const toolcall = input.toolcall === "yes" ? true : input.toolcall === "no" ? false : undefined;

  if (!input.id.trim()) throw new Error("Model ID is required");
  return {
    id: input.id.trim(),
    name: input.name.trim() || input.id.trim(),
    context: limit(input.context),
    output: limit(input.output),
    reasoning: input.reasoning === "yes" ? true : input.reasoning === "no" ? false : null,
    modalities: input.inputFormats.trim() || input.outputFormats.trim() ? { input: formats(input.inputFormats), output: formats(input.outputFormats) } : null,
    variants,
    ...(toolcall !== undefined ? { toolcall } : {}),
    ...(Object.keys(cost).length > 0 ? { cost } : {}),
    ...(modelOptions ? { options: modelOptions } : {}),
  };
}

function ModelEditor({ initial, provider, client, busy, onSave, onSaveBatch, onClose }: { initial: ModelDefinition | null; provider: ConfiguredModelProvider | undefined; client: ModelSettingsClient; busy: boolean; onClose: () => void; onSave: (model: ModelDefinition) => Promise<void>; onSaveBatch: (models: ModelDefinition[]) => Promise<void> }) {
  const { t } = useTranslation("settings");
  const [id, setId] = useState(initial?.id ?? "");
  const [name, setName] = useState(initial?.name ?? "");
  const [context, setContext] = useState(initial?.context?.toString() ?? "");
  const [output, setOutput] = useState(initial?.output?.toString() ?? "");
  const [reasoning, setReasoning] = useState(initial?.reasoning === true ? "yes" : initial?.reasoning === false ? "no" : "unknown");
  const [toolcall, setToolcall] = useState(initial?.toolcall === true ? "yes" : initial?.toolcall === false ? "no" : "unknown");
  const [inputFormats, setInputFormats] = useState(initial?.modalities?.input.join(", ") ?? "");
  const [outputFormats, setOutputFormats] = useState(initial?.modalities?.output.join(", ") ?? "");
  const [variants, setVariants] = useState(initial?.variants ? JSON.stringify(initial.variants, null, 2) : "");
  const [costInput, setCostInput] = useState(initial?.cost?.input?.toString() ?? "");
  const [costOutput, setCostOutput] = useState(initial?.cost?.output?.toString() ?? "");
  const [costCacheRead, setCostCacheRead] = useState(initial?.cost?.cache_read?.toString() ?? "");
  const [costCacheWrite, setCostCacheWrite] = useState(initial?.cost?.cache_write?.toString() ?? "");
  const [modelOptions, setModelOptions] = useState(initial?.options ? JSON.stringify(initial.options, null, 2) : "");
  const [found, setFound] = useState<{ id: string; context: number | null }[]>([]);
  const [selectedDiscovered, setSelectedDiscovered] = useState<string[]>([]);
  const [discovering, setDiscovering] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const existingIds = useMemo(() => new Set((provider?.models ?? []).map((m) => m.id)), [provider]);

  const discover = async () => {
    if (!provider) return;
    setDiscovering(true); setError(null);
    try {
      const result = await client.discover({ providerId: provider.id, baseURL: provider.baseURL, kind: provider.npm === "@ai-sdk/anthropic" ? "anthropic" : "openai" });
      setFound(result.models);
      setSelectedDiscovered([]);
    } catch (e) { setError(e instanceof Error ? e.message : String(e)); }
    finally { setDiscovering(false); }
  };

  const saveSelectedDiscovered = async () => {
    setError(null);
    const chosen = found
      .filter((item) => selectedDiscovered.includes(item.id) && !existingIds.has(item.id))
      .map((item): ModelDefinition => ({
        id: item.id,
        name: item.id,
        context: item.context ?? null,
        output: null,
        reasoning: null,
        modalities: null,
        variants: null,
      }));
    if (chosen.length === 0) return;
    try {
      await onSaveBatch(chosen);
    } catch (e) { setError(e instanceof Error ? e.message : String(e)); }
  };

  const submit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault(); setError(null);
    try {
      if (!initial && !id.trim() && selectedDiscovered.length > 0) {
        await saveSelectedDiscovered();
        return;
      }
      if (!initial && existingIds.has(id.trim())) throw new Error(t("modelConfig.modelExists"));
      await onSave(parseModelEditor({
        id,
        name,
        context,
        output,
        reasoning,
        inputFormats,
        outputFormats,
        variants,
        toolcall,
        costInput,
        costOutput,
        costCacheRead,
        costCacheWrite,
        options: modelOptions,
      }));
    } catch (e) { setError(e instanceof Error ? e.message : String(e)); }
  };

  const toggleDiscovered = (modelId: string) => {
    setSelectedDiscovered((prev) => (prev.includes(modelId) ? prev.filter((item) => item !== modelId) : [...prev, modelId]));
  };

  const addableFound = found.filter((item) => !existingIds.has(item.id));
  const halfLimitEntered = Boolean(context.trim()) !== Boolean(output.trim());

  return <EditorFrame title={t(initial ? "modelConfig.editModel" : "modelConfig.addModel")} busy={busy || discovering} onClose={onClose} onSubmit={(event) => void submit(event)}>
    <Field label={t("modelConfig.modelId")}><input autoFocus value={id} disabled={initial !== null} onChange={(e) => setId(e.target.value)} className={inputCls("w-full")} /></Field>
    <Field label={t("modelConfig.modelName")}><input value={name} onChange={(e) => setName(e.target.value)} className={inputCls("w-full")} /></Field>
    {!initial && provider && customEndpoint(provider) && <div>
      <div className="flex flex-wrap items-center gap-2">
        <button type="button" className={actionClass} disabled={busy || discovering} onClick={() => void discover()}>{discovering ? <Loader2 size={12} className="animate-spin" /> : <RefreshCw size={12} />}{t("providers.fetchModels")}</button>
        {addableFound.length > 0 && (
          <button type="button" className={actionClass} disabled={busy} onClick={() => setSelectedDiscovered(selectedDiscovered.length === addableFound.length ? [] : addableFound.map((m) => m.id))}>
            {t(selectedDiscovered.length === addableFound.length ? "modelConfig.clearSelection" : "modelConfig.selectAllNew", { count: addableFound.length })}
          </button>
        )}
        {selectedDiscovered.length > 0 && (
          <button type="button" className="inline-flex items-center gap-1 rounded-input bg-accent px-2.5 py-1 text-xs font-medium text-white disabled:opacity-40" disabled={busy} onClick={() => void saveSelectedDiscovered()}>
            {t("modelConfig.addSelected", { count: selectedDiscovered.length })}
          </button>
        )}
      </div>
      <p className="mt-1 text-[11px] text-muted">{t("modelConfig.discoverHint")}</p>
      {found.length > 0 && <div className="mt-2 max-h-40 space-y-1 overflow-y-auto rounded border border-faint p-2">
        {found.map((model) => {
          const exists = existingIds.has(model.id);
          const checked = selectedDiscovered.includes(model.id);
          return <div key={model.id} className="flex items-center justify-between gap-2 text-xs">
            <label className="flex min-w-0 flex-1 cursor-pointer items-center gap-2">
              <input type="checkbox" disabled={exists || busy} checked={exists || checked} onChange={() => toggleDiscovered(model.id)} />
              <span className="min-w-0 truncate font-mono">{model.id}</span>
            </label>
            <button type="button" className={actionClass} disabled={exists} onClick={() => { setId(model.id); setName(model.id); setContext(model.context?.toString() ?? ""); }}>
              {t(exists ? "modelConfig.alreadyAdded" : "modelConfig.fillSingle")}
            </button>
          </div>;
        })}
      </div>}
    </div>}
    <div className="grid gap-3 sm:grid-cols-2">
      <Field label={t("providers.fieldContext")}><input type="number" min="1" step="1" value={context} onChange={(e) => setContext(e.target.value)} placeholder={t("modelConfig.unknown")} className={inputCls("w-full")} /></Field>
      <Field label={t("modelConfig.output")}><input type="number" min="1" step="1" value={output} onChange={(e) => setOutput(e.target.value)} placeholder={t("modelConfig.unknown")} className={inputCls("w-full")} /></Field>
    </div>
    {halfLimitEntered && <p className="text-[11px] text-warn">{t("modelConfig.limitPairHint")}</p>}
    <div className="grid gap-3 sm:grid-cols-2">
      <Field label={t("modelConfig.reasoning")}><select value={reasoning} onChange={(e) => setReasoning(e.target.value)} className={inputCls("w-full")}><option value="unknown">{t("modelConfig.unknown")}</option><option value="yes">{t("modelConfig.supported")}</option><option value="no">{t("modelConfig.unsupported")}</option></select></Field>
      <Field label={t("modelConfig.toolcall")}><select value={toolcall} onChange={(e) => setToolcall(e.target.value)} className={inputCls("w-full")}><option value="unknown">{t("modelConfig.unknown")}</option><option value="yes">{t("modelConfig.supported")}</option><option value="no">{t("modelConfig.unsupported")}</option></select></Field>
    </div>
    <details>
      <summary className="cursor-pointer text-xs text-muted">{t("modelConfig.advanced")}</summary>
      <div className="mt-3 space-y-3 rounded border border-faint bg-surface-2/20 p-3">
        <div className="grid gap-3 sm:grid-cols-2">
          <Field label={t("modelConfig.inputFormats")}><input value={inputFormats} onChange={(e) => setInputFormats(e.target.value)} placeholder={INPUT_FORMATS_EXAMPLE} className={inputCls("w-full")} /></Field>
          <Field label={t("modelConfig.outputFormats")}><input value={outputFormats} onChange={(e) => setOutputFormats(e.target.value)} placeholder={OUTPUT_FORMATS_EXAMPLE} className={inputCls("w-full")} /></Field>
        </div>
        <div className="grid gap-3 sm:grid-cols-2">
          <Field label={t("modelConfig.costInput")}><input type="number" min="0" step="any" value={costInput} onChange={(e) => setCostInput(e.target.value)} placeholder={t("modelConfig.unknown")} className={inputCls("w-full")} /></Field>
          <Field label={t("modelConfig.costOutput")}><input type="number" min="0" step="any" value={costOutput} onChange={(e) => setCostOutput(e.target.value)} placeholder={t("modelConfig.unknown")} className={inputCls("w-full")} /></Field>
          <Field label={t("modelConfig.costCacheRead")}><input type="number" min="0" step="any" value={costCacheRead} onChange={(e) => setCostCacheRead(e.target.value)} placeholder={t("modelConfig.unknown")} className={inputCls("w-full")} /></Field>
          <Field label={t("modelConfig.costCacheWrite")}><input type="number" min="0" step="any" value={costCacheWrite} onChange={(e) => setCostCacheWrite(e.target.value)} placeholder={t("modelConfig.unknown")} className={inputCls("w-full")} /></Field>
        </div>
        <Field label={t("modelConfig.variants")}><textarea rows={3} value={variants} onChange={(e) => setVariants(e.target.value)} placeholder={VARIANTS_EXAMPLE} className={inputCls("w-full font-mono text-xs")} /></Field>
        <Field label={t("modelConfig.modelOptions")}><textarea rows={3} value={modelOptions} onChange={(e) => setModelOptions(e.target.value)} placeholder={OPTIONS_EXAMPLE} className={inputCls("w-full font-mono text-xs")} /></Field>
      </div>
    </details>
    {error && <p role="alert" className="break-words text-xs text-error">{error}</p>}
  </EditorFrame>;
}
