import { parseWorkflowDefinition } from "@ai4s/sdk";
import { cloneElement, useCallback, useEffect, useId, useMemo, useRef, useState, type CSSProperties, type DragEvent, type FocusEvent, type ReactElement } from "react";
import { useTranslation } from "react-i18next";
import { Link, useNavigate } from "react-router-dom";
import { AlertCircle, ArrowLeft, Bot, Box, Check, CheckCircle2, Clock, Copy, Cpu, FolderOpen, GitBranch, GitMerge, GripVertical, Layers, PanelLeftClose, PanelLeftOpen, Play, RefreshCw, Save, Search, ShieldCheck, SlidersHorizontal, Sparkles, Trash2, X } from "lucide-react";
import type {
  WorkflowCapabilities, WorkflowClient, WorkflowControl, WorkflowDefinition, SavedWorkflow, WorkflowEvent,
  WorkflowExpert, WorkflowNode, WorkflowNodeExecution, WorkflowNodeTestResult, WorkflowSnapshot, WorkflowEngineStatus, WorkflowEngineId, WorkflowValidationResult,
} from "@ai4s/sdk";
import { flattenModelOptions, selectableModelOptions } from "@/components/settings/modelCatalog";
import { ConfirmDialog } from "@/components/ui/ConfirmDialog";
import { describeWorkflowNodeSummary } from "@/components/workflow/DagPreview";
import { WorkflowTemplates } from "@/components/workflow/WorkflowTemplates";
import { WorkflowLibrary, type WorkflowLibraryEntry } from "@/components/workflow/WorkflowLibrary";
import { WorkflowCanvas, WORKFLOW_PALETTE_TYPE, setActivePaletteDragItem, type WorkflowPaletteItem, type WorkflowPaletteNodeKind } from "@/components/workflow/WorkflowCanvas";
import {
  CapabilitySelectHelpers,
  InputSchemaEditor,
  KeyValueMapEditor,
  LoopBodyEditor,
  NodeTestPanel,
  ReliabilitySection,
  RunInputsModal,
  collectNestedVarTokens,
} from "@/components/workflow/NodeInspectorExtras";
import { layoutDag } from "@/components/workflow/dagLayout";
import { getPaletteKindVisual, getWorkflowNodeVisual } from "@/components/workflow/nodeVisuals";
import { missingWorkflowExperts, insertWorkflowModule, WORKFLOW_TEMPLATES } from "@/lib/workflowTemplates";
import { cn } from "@/lib/cn";
import { getClient, useRuntimeStore } from "@/lib/runtime";
import { openExternal } from "@/lib/tauri";
import { getWorkflowClient } from "@/lib/workflow";
import { isGatewayWeb, signedInAccount } from "@/lib/webMode";

const inputClass = "w-full min-w-0 rounded-lg border border-border bg-surface px-2.5 py-1.5 text-sm text-text outline-none transition-colors focus:border-accent focus:ring-2 focus:ring-accent/15";
const buttonClass = "inline-flex items-center justify-center gap-1.5 rounded-lg border border-border bg-surface px-3 py-1.5 text-sm font-medium text-text transition-colors hover:bg-surface-2 disabled:cursor-not-allowed disabled:opacity-40";
const NODE_AREAS = { run: "run", editor: "editor" } as const;
const ENGINE_OPTIONS: readonly { id: WorkflowEngineId; label: string }[] = [
  { id: "langgraph", label: "LangGraph" },
  { id: "evoflow", label: "EvoFlow" },
];
const BUILDER_PANES = ["palette", "canvas", "properties"] as const;
const RUN_FILTER_KEYS = ["all", "active", "attention", "done"] as const;
const INSTALL_CONFIRM_TONE = "default";
const LIMIT_FIELDS: [keyof WorkflowDefinition["limits"], number, number][] = [
  ["maxParallelNodes", 1, 8], ["maxNodes", 1, 64], ["maxAttempts", 1, 5], ["maxAssignments", 1, 1000],
];
const PALETTE_GROUPS: readonly {
  id: string;
  labelKey: string;
  defaultLabel: string;
  items: readonly {
    kind: WorkflowPaletteNodeKind;
    labelKey: string;
    defaultLabel: string;
    hintKey: string;
    defaultHint: string;
    usesI18nPrimaryButton?: boolean;
  }[];
}[] = [
  {
    id: "compute",
    labelKey: "workflows.studio.groupCompute",
    defaultLabel: "Code & integrations",
    items: [
      { kind: "code", labelKey: "workflows.v2.code", defaultLabel: "Code", hintKey: "workflows.studio.hintCode", defaultHint: "Python, R or Shell script" },
      { kind: "tool", labelKey: "workflows.v2.tool", defaultLabel: "Tool", hintKey: "workflows.studio.hintTool", defaultHint: "MCP or built-in workspace tool" },
      { kind: "http", labelKey: "workflows.v2.http", defaultLabel: "HTTP", hintKey: "workflows.studio.hintHttp", defaultHint: "REST API webhook request" },
    ],
  },
  {
    id: "logic",
    labelKey: "workflows.studio.groupLogic",
    defaultLabel: "Flow & data transform",
    items: [
      { kind: "if_else", labelKey: "workflows.v2.ifElse", defaultLabel: "If / Else", hintKey: "workflows.studio.hintIfElse", defaultHint: "Route branches by condition" },
      { kind: "loop", labelKey: "workflows.v2.loop", defaultLabel: "Loop", hintKey: "workflows.studio.hintLoop", defaultHint: "Iterate for-each or while" },
      { kind: "jinja", labelKey: "workflows.v2.jinja", defaultLabel: "Template", hintKey: "workflows.studio.hintJinja", defaultHint: "Render text from variables" },
      { kind: "json_extract", labelKey: "workflows.v2.jsonExtract", defaultLabel: "JSON", hintKey: "workflows.studio.hintJson", defaultHint: "Extract nested JSON values" },
    ],
  },
  {
    id: "human",
    labelKey: "workflows.studio.groupHuman",
    defaultLabel: "Governance & reuse",
    items: [
      { kind: "human_gate", labelKey: "workflows.v2.humanGate", defaultLabel: "Gate", hintKey: "workflows.studio.hintGate", defaultHint: "Human review & approval form" },
      { kind: "subworkflow", labelKey: "workflows.v2.subworkflow", defaultLabel: "Subflow", hintKey: "workflows.studio.hintSubflow", defaultHint: "Invoke another saved workflow" },
    ],
  },
];
const CODE_LANG_OPTIONS = [
  { value: "python", labelKey: "workflows.v2.langPython", defaultLabel: "Python" },
  { value: "r", labelKey: "workflows.v2.langR", defaultLabel: "R" },
  { value: "shell", labelKey: "workflows.v2.langShell", defaultLabel: "Shell" },
] as const;
const HTTP_METHOD_OPTIONS = ["GET", "POST", "PUT", "PATCH", "DELETE"] as const;

interface Admission { definition: WorkflowDefinition; requestId: string; inputs?: Record<string, unknown> }
function readAdmission(key: string): Admission | null {
  try {
    const raw = sessionStorage.getItem(key);
    const value: unknown = raw ? JSON.parse(raw) : null;
    if (typeof value !== "object" || value === null || !("requestId" in value) || typeof value.requestId !== "string" || !("definition" in value)) return null;
    const inputs = "inputs" in value && typeof value.inputs === "object" && value.inputs !== null ? (value.inputs as Record<string, unknown>) : undefined;
    return { definition: parseWorkflowDefinition(value.definition), requestId: value.requestId, ...(inputs ? { inputs } : {}) };
  } catch { return null; }
}

function newDefinition(): WorkflowDefinition {
  return { schemaVersion: 1, title: "", goal: "", nodes: [], limits: { maxParallelNodes: 2, maxNodes: 12, maxAttempts: 2, maxAssignments: 24 } };
}

const thermalSources = {
  cod: "COD",
  mp: "Materials Project",
  oqmd: "OQMD",
  aflow: "AFLOW",
  mc3d: "Materials Cloud MC3D",
  jarvis: "NIST JARVIS-DFT",
};

const thermalRecordPrefixes = {
  cod: "https://www.crystallography.net/cod/",
  aflow: "https://aflow.org/AFLOWDATA/",
  mc3d: "https://optimade.materialscloud.org/main/mc3d-pbesol-v2/v1/structures/",
  jarvis: "https://jarvis.nist.gov/optimade/jarvisdft/v1/structures/?",
};

function ThermalSourceSummary({ outputs }: { outputs: unknown }) {
  const { t } = useTranslation("pages");
  if (!outputs || typeof outputs !== "object" || !("source_summary" in outputs)) return null;
  const sources = outputs.source_summary;
  if (!sources || typeof sources !== "object") return null;
  return (
    <section className="space-y-2 text-xs text-muted">
      <h4 className="font-medium text-text">{t("workflows.thermalSources.title")}</h4>
      <ul className="grid gap-2 sm:grid-cols-2">
        {Object.entries(thermalSources).map(([id, name]) => {
          const source: unknown = (sources as Record<string, unknown>)[id];
          if (!source || typeof source !== "object") return null;
          const { attempted, failed, skipped, zero_hits, incomplete, reason, http_status, records, structures,
            url, skipped_reasons } = source as Record<string, unknown>;
          if (typeof attempted !== "number" || typeof failed !== "number" || typeof skipped !== "number") {
            return null;
          }
          if (id === "jarvis" && attempted === 0 && skipped === 0) return null;
          const prefix = thermalRecordPrefixes[id as keyof typeof thermalRecordPrefixes];
          const skipReasons = skipped_reasons && typeof skipped_reasons === "object"
            ? Object.entries(skipped_reasons) : [];
          return (
            <li key={id} className="min-w-0 space-y-1 rounded-input border border-border-faint p-2">
              <p className="font-medium text-text">{name}</p>
              <p>{t("workflows.thermalSources.counts", { attempted, failed, skipped })}</p>
              {typeof records === "number" && typeof structures === "number" && attempted > 0 &&
                <p>{t("workflows.thermalSources.records", { records, structures })}</p>}
              {typeof zero_hits === "number" && zero_hits > 0 &&
                <p>{t("workflows.thermalSources.zeroHits", { count: zero_hits })}</p>}
              {typeof incomplete === "number" && incomplete > 0 &&
                <p className="text-warn">{t("workflows.thermalSources.incomplete", { count: incomplete })}</p>}
              {typeof reason === "string" && <p className="text-warn">
                {t(`workflows.thermalSources.reasons.${reason}`, {
                  defaultValue: t("workflows.thermalSources.reasons.query_failed"),
                })}
                {typeof http_status === "number" && ` (HTTP ${http_status})`}
              </p>}
              {skipReasons.map(([key, count]) => (key === "source_unavailable" || key === "budget_exhausted") &&
                typeof count === "number" &&
                <p className="text-warn" key={key}>{t(`workflows.thermalSources.skips.${key}`, { count })}</p>)}
              {prefix && typeof url === "string" && url.startsWith(prefix) &&
                <a className="text-link" href={url} target="_blank" rel="noreferrer" onClick={(event) => {
                  if (isGatewayWeb) return;
                  event.preventDefault();
                  void openExternal(url);
                }}>
                  {t("workflows.thermalSources.recordLink", { name })}
                </a>}
            </li>
          );
        })}
      </ul>
      {"phase_coverage" in outputs && typeof outputs.phase_coverage === "object" && outputs.phase_coverage !== null &&
        Object.keys(outputs.phase_coverage).length > 0 && <details>
          <summary className="cursor-pointer">{t("workflows.thermalSources.phases.title")}</summary>
          <ul className="mt-1 space-y-1">
            {Object.entries(outputs.phase_coverage).map(([system, status]) => typeof status === "string" &&
              <li key={system} className={status === "complete" ? undefined : "text-warn"}>
                {system} · {t(`workflows.thermalSources.phases.${status}`, { defaultValue: status })}
              </li>)}
          </ul>
        </details>}
      {"needs_candidate_formulas" in outputs && outputs.needs_candidate_formulas === true &&
        <p className="text-warn">{t("workflows.thermalSources.needFormulas")}</p>}
    </section>
  );
}

function readyToEditAgain(run: WorkflowSnapshot): boolean {
  return (run.control !== "running" || ["complete", "failed", "cancelled"].includes(run.status))
    && !run.nodes.some((node) => ["preparing", "dispatching", "running", "awaiting_approval", "cancelling", "recovery_required"].includes(node.status));
}

function downloadJson(name: string, value: unknown): void {
  const url = URL.createObjectURL(new Blob([JSON.stringify(value, null, 2)], { type: "application/json" }));
  const anchor = document.createElement("a");
  anchor.href = url;
  anchor.download = name;
  anchor.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

export function WorkflowsPage() {
  const { t } = useTranslation("pages");
  const activeWorkspace = useRuntimeStore((state) => state.workspace);
  const projects = useRuntimeStore((state) => state.projects);
  const [requestedWorkspace, setRequestedWorkspace] = useState("");
  const workspace = requestedWorkspace || activeWorkspace || undefined;
  const client = useMemo(() => workspace ? getWorkflowClient(workspace) : null, [workspace]);
  const owner = !isGatewayWeb || signedInAccount() === null;
  const workspaceKey = workspace ?? "default";
  const workspaceSelectId = useId();
  return (
    <div className="flex h-full flex-col overflow-hidden bg-bg">
      {!owner ? (
        <>
          <header className="flex shrink-0 flex-wrap items-center justify-between gap-3 border-b border-border bg-surface/90 px-4 py-2.5 sm:px-6">
            <h1 className="font-serif text-xl leading-tight text-text">{t("workflows.title")}</h1>
          </header>
          <div className="flex-1 overflow-y-auto px-4 py-6 sm:px-6">
            <p className="mx-auto max-w-[1440px] text-sm text-muted">{t("workflows.ownerRequired")}</p>
          </div>
        </>
      ) : client ? (
        <WorkflowWorkbench
          key={workspaceKey}
          client={client}
          workspace={workspaceKey}
          storageKey={`ai4s.workflow-admission:${workspaceKey}`}
          workspacePicker={{ activeWorkspace, projects, requestedWorkspace, setRequestedWorkspace, workspaceSelectId }}
        />
      ) : (
        <>
          <header className="flex shrink-0 flex-wrap items-center justify-between gap-3 border-b border-border bg-surface/90 px-4 py-2.5 sm:px-6">
            <div className="flex min-w-0 items-center gap-2.5">
              <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-xl bg-accent/10 text-accent">
                <GitBranch size={17} />
              </div>
              <h1 className="font-serif text-xl leading-tight text-text">{t("workflows.title")}</h1>
            </div>
            <div className="flex items-center gap-2">
              <label htmlFor={workspaceSelectId} className="shrink-0 text-xs font-medium text-muted">
                {t("workflows.workspace")}
              </label>
              <select
                id={workspaceSelectId}
                className="max-w-[260px] rounded-lg border border-border bg-surface px-2.5 py-1.5 text-xs text-text outline-none focus:border-accent"
                value={requestedWorkspace}
                onChange={(event) => setRequestedWorkspace(event.target.value)}
              >
                <option value="">{t("workflows.currentWorkspace", { path: activeWorkspace ?? "" })}</option>
                {projects.map((project) => <option key={project.id} value={project.path}>{project.name}</option>)}
              </select>
            </div>
          </header>
          <div className="flex-1 overflow-y-auto px-4 py-6 sm:px-6">
            <div className="mx-auto max-w-[1440px] space-y-5">
              <WorkflowTemplates experts={[]} busy={false} />
              <p className="text-sm text-muted">{t("workflows.hostRequired")}</p>
            </div>
          </div>
        </>
      )}
    </div>
  );
}

interface WorkspacePickerProps {
  activeWorkspace: string | null;
  projects: { id: string; name: string; path: string }[];
  requestedWorkspace: string;
  setRequestedWorkspace: (value: string) => void;
  workspaceSelectId: string;
}

function WorkflowWorkbench({ client, storageKey, workspace, workspacePicker }: {
  client: WorkflowClient;
  storageKey: string;
  workspace: string;
  workspacePicker: WorkspacePickerProps;
}) {
  const navigate = useNavigate();
  const [thermalGoal, setThermalGoal] = useState("");
  const { t } = useTranslation("pages");
  const [library, setLibrary] = useState<{ project: SavedWorkflow[]; builtin: SavedWorkflow[] }>({ project: [], builtin: [] });
  const [runs, setRuns] = useState<WorkflowSnapshot[]>([]);
  const [experts, setExperts] = useState<WorkflowExpert[]>([]);
  const [editing, setEditing] = useState<SavedWorkflow | null>(null);
  const [definition, setDefinition] = useState<WorkflowDefinition>(newDefinition);
  const [pendingAdmission, setPendingAdmission] = useState<Admission | null>(() => readAdmission(storageKey));
  const [selectedRun, setSelectedRun] = useState<string | null>(null);
  const [events, setEvents] = useState<WorkflowEvent[]>([]);
  const [busy, setBusy] = useState(false);
  const actionInFlight = useRef(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [loaded, setLoaded] = useState(false);
  const [acknowledging, setAcknowledging] = useState<string | null>(null);
  const [builtinSource, setBuiltinSource] = useState<string | null>(null);
  const [view, setView] = useState<"library" | "builder" | "run">("library");
  const [builderPane, setBuilderPane] = useState<"palette" | "canvas" | "properties">("canvas");
  const [paletteOpen, setPaletteOpen] = useState(true);
  const [paletteQuery, setPaletteQuery] = useState("");
  const [runFilter, setRunFilter] = useState<"all" | "active" | "attention" | "done">("all");
  const [engine, setEngine] = useState<WorkflowEngineStatus | null>(null);
  const [installConfirmation, setInstallConfirmation] = useState<WorkflowEngineId | null>(null);
  const [moduleId, setModuleId] = useState("builtin:literatureReview");
  const [modulePredecessor, setModulePredecessor] = useState("");
  const [generationGoal, setGenerationGoal] = useState("");
  const [generating, setGenerating] = useState(false);
  const [canvasGeneration, setCanvasGeneration] = useState(0);
  const [selectedNode, setSelectedNode] = useState<string | null>(null);
  const [capabilities, setCapabilities] = useState<WorkflowCapabilities | null>(null);
  const [validationResult, setValidationResult] = useState<WorkflowValidationResult | null>(null);
  const [showValidationDetails, setShowValidationDetails] = useState(false);
  const [pinnedOutputs, setPinnedOutputs] = useState<Record<string, Record<string, unknown>>>({});
  const [pendingRunInputsFor, setPendingRunInputsFor] = useState<WorkflowDefinition | null>(null);
  const providers = useRuntimeStore((state) => state.providers);
  const models = useMemo(() => selectableModelOptions(flattenModelOptions(providers)), [providers]);
  const run = runs.find((item) => item.runId === selectedRun) ?? null;
  const missingExperts = useMemo(() => missingWorkflowExperts(definition, experts), [definition, experts]);
  const activeEngine: WorkflowEngineId = engine?.defaultEngine ?? engine?.engine ?? "langgraph";
  const activeEngineStatus = engine?.engines?.[activeEngine] ?? engine;
  const filteredRuns = useMemo(() => {
    if (runFilter === "all") return runs;
    if (runFilter === "active") return runs.filter((item) => ["running", "pausing", "cancelling"].includes(item.status));
    if (runFilter === "attention") {
      return runs.filter((item) =>
        ["paused", "failed", "recovery_required"].includes(item.status)
        || item.nodes.some((n) => n.status === "awaiting_approval"),
      );
    }
    return runs.filter((item) => ["complete", "cancelled"].includes(item.status));
  }, [runs, runFilter]);

  const refresh = useCallback(async () => {
    const [result, saved, status] = await Promise.all([client.list(), client.library(), client.engineStatus()]);
    setLibrary(saved);
    setEngine(status);
    setRuns(result.runs);
    setLoaded(true);
  }, [client]);

  useEffect(() => {
    let active = true;
    let timer: ReturnType<typeof setTimeout>;
    const poll = async () => {
      try {
        const [result, saved, status] = await Promise.all([client.list(), client.library(), client.engineStatus()]);
        if (active) { setLibrary(saved); setEngine(status); setRuns(result.runs); setLoaded(true); }
      } catch (reason) {
        if (active) setError(String(reason));
      } finally {
        if (active) timer = setTimeout(() => void poll(), 1500);
      }
    };
    void poll();
    void (typeof client.experts === "function" ? client.experts() : Promise.resolve([]))
      .then((result) => { if (active) setExperts(result); })
      .catch((reason: unknown) => { if (active) setError(String(reason)); });
    if (typeof client.capabilities === "function") {
      void client.capabilities().then((caps) => { if (active) setCapabilities(caps); }).catch(() => {});
    }
    return () => { active = false; clearTimeout(timer); };
  }, [client]);

  useEffect(() => {
    if (view !== "builder" || definition.nodes.length === 0 || typeof client.validate !== "function") {
      setValidationResult(null);
      return;
    }
    let active = true;
    const handle = setTimeout(() => {
      void client.validate(definition)
        .then((res) => { if (active) setValidationResult(res); })
        .catch(() => { /* optional host check */ });
    }, 350);
    return () => { active = false; clearTimeout(handle); };
  }, [client, definition, view]);

  useEffect(() => {
    let active = true;
    if (!selectedRun) { setEvents([]); return; }
    void client.events(selectedRun).then((result) => { if (active) setEvents(result); }).catch((reason: unknown) => { if (active) setError(String(reason)); });
    return () => { active = false; };
  }, [client, selectedRun, run?.sequence]);

  const act = async (operation: () => Promise<void>) => {
    if (actionInFlight.current) return;
    actionInFlight.current = true;
    setBusy(true); setError(null); setNotice(null);
    try { await operation(); await refresh(); }
    catch (reason) { setError(String(reason)); }
    finally { actionInFlight.current = false; setBusy(false); }
  };

  const save = async () => {
    const saved = await client.save({ ...(editing ? { id: editing.id, expectedVersion: editing.version } : {}), scope: editing?.scope ?? "project", definition });
    setEditing(saved); setDefinition(saved.definition);
    setNotice(t("workflows.saved"));
  };
  const saveBuiltin = async () => {
    if (!builtinSource) return;
    const previous = library.builtin.find((item) => item.id === builtinSource);
    const saved = await client.save({ id: builtinSource, scope: "builtin", definition, ...(previous ? { expectedVersion: previous.version } : {}) });
    setEditing(saved); setDefinition(saved.definition); setNotice(t("workflows.builtinSaved"));
  };
  const generate = () => {
    if (!generationGoal.trim() || busy) return;
    void act(async () => {
      setGenerating(true);
      try {
        const generated = await client.generate(generationGoal.trim());
        setDefinition(generated); setEditing(null); setBuiltinSource(null); setSelectedRun(null);
        setModulePredecessor(""); setSelectedNode(generated.nodes[0]?.id ?? null); setCanvasGeneration((current) => current + 1);
        setNotice(t("workflows.generation.generated"));
      } finally { setGenerating(false); }
    });
  };

  const editRun = async () => {
    if (!run) return;
    const original = await client.export(run.runId);
    setDefinition(original.revision.definition); setEditing(null); setBuiltinSource(null); setSelectedRun(null);
    setView("builder"); setModulePredecessor(""); setSelectedNode(original.revision.definition.nodes[0]?.id ?? null);
    setNotice(t("workflows.temporaryFromRun"));
  };

  const restartThermalRun = async (runId: string) => {
    const requestId = Array.from(crypto.getRandomValues(new Uint32Array(4)), (word) => word.toString(16).padStart(8, "0")).join("");
    const result = await client.restartThermalResearch(runId, requestId);
    setSelectedRun(result.runId);
    setSelectedNode(null);
  };

  const admit = async (admission: Admission) => {
    setPendingAdmission(admission);
    try { sessionStorage.setItem(storageKey, JSON.stringify(admission)); } catch { /* The host receipt remains authoritative. */ }
    const result = await client.startTemporary(admission.definition, admission.requestId, admission.inputs);
    try { sessionStorage.removeItem(storageKey); } catch { /* The host receipt remains authoritative. */ }
    setPendingAdmission(null);
    setSelectedRun(result.runId); setView("run");
  };

  const builtins = useMemo<WorkflowLibraryEntry[]>(() => {
    const defaults = WORKFLOW_TEMPLATES.map((template) => {
      const saved = library.builtin.find((item) => item.id === template.id) ?? null;
      return { id: template.id, definition: saved?.definition ?? template.definition, saved };
    });
    return [...defaults, ...library.builtin.filter((saved) => !WORKFLOW_TEMPLATES.some((template) => template.id === saved.id)).map((saved) => ({ id: saved.id, definition: saved.definition, saved }))];
  }, [library.builtin]);
  const modules = [...builtins.map((entry) => ({ id: `builtin:${entry.id}`, definition: entry.definition })), ...library.project.map((saved) => ({ id: `project:${saved.id}`, definition: saved.definition }))];
  const loadEntry = (entry: WorkflowLibraryEntry) => {
    setDefinition(structuredClone(entry.definition)); setEditing(entry.saved); setBuiltinSource(entry.saved?.scope === "project" ? null : entry.id);
    setSelectedRun(null); setSelectedNode(entry.definition.nodes[0]?.id ?? null); setModulePredecessor(""); setView("builder");
    setNotice(t("workflows.temporaryLoaded"));
  };
  const validNode = (node: WorkflowNode): boolean => {
    switch (node.kind) {
      case "agent": return Boolean(node.goal.trim() && node.expertId.trim());
      case "llm": return Boolean(node.userPrompt.trim());
      case "code": return Boolean(node.script?.trim() || node.scriptPath?.trim());
      case "tool": return Boolean(node.serverId.trim() && node.toolName.trim());
      case "http": return Boolean(node.url.trim());
      case "template": return node.template === "join" ? node.dependsOn.length > 0 : Boolean(node.source?.trim());
      case "if_else": return node.branches.length > 0 && Boolean(node.defaultBranchId.trim());
      case "loop": return node.bodyNodes.length > 0 && node.maxIterations >= 1 && node.maxIterations <= 20;
      case "human_gate": return Boolean(node.prompt.trim());
      case "subworkflow": return Boolean(node.workflowId.trim());
    }
  };
  const validDefinition = (candidate: WorkflowDefinition): boolean => Boolean(candidate.title.trim() && candidate.goal.trim() && candidate.nodes.length > 0
    && candidate.nodes.length <= candidate.limits.maxNodes && !layoutDag(candidate.nodes).invalid
    && LIMIT_FIELDS.every(([key, min, max]) => Number.isInteger(candidate.limits[key]) && candidate.limits[key] >= min && candidate.limits[key] <= max)
    && candidate.nodes.every(validNode));
  const canRun = (candidate: WorkflowDefinition): boolean => activeEngineStatus?.ready === true && !busy && pendingAdmission === null && validDefinition(candidate) && missingWorkflowExperts(candidate, experts).length === 0;
  const runDefinition = (candidate: WorkflowDefinition) => {
    if (!canRun(candidate)) return;
    if ((candidate.inputsSchema?.length ?? 0) > 0) {
      setPendingRunInputsFor(structuredClone(candidate));
      return;
    }
    void act(() => admit({ definition: structuredClone(candidate), requestId: crypto.randomUUID() }));
  };
  const newWorkflow = () => {
    setEditing(null); setBuiltinSource(null); setDefinition(newDefinition()); setSelectedRun(null); setSelectedNode(null); setModulePredecessor(""); setView("builder"); setNotice(null);
  };
  const createPaletteNode = (kind: WorkflowPaletteNodeKind, id: string): WorkflowNode => {
    switch (kind) {
      case "agent":
        return { kind: "agent", id, expertId: experts[0]?.id ?? "", goal: "", model: { kind: "inherit-expert" }, dependsOn: [], inputs: [], viewpoint: null, outputContract: { artifacts: [], requireEvidence: false } };
      case "llm":
        return { kind: "llm", id, dependsOn: [], model: { kind: "inherit-expert" }, systemPrompt: null, userPrompt: "", inputs: [], outputContract: { artifacts: [], requireEvidence: false } };
      case "code":
        return { kind: "code", id, dependsOn: [], language: "python", script: "import json, os\nwith open(os.environ['SCIMESH_OUTPUT_JSON'], 'w') as f:\n    json.dump({'ok': True}, f)\n", inputs: [], outputContract: { artifacts: [], requireEvidence: false } };
      case "tool":
        return { kind: "tool", id, dependsOn: [], serverId: "matscope", toolName: "list_files", arguments: { path: "." }, outputContract: { artifacts: [], requireEvidence: false } };
      case "http":
        return { kind: "http", id, dependsOn: [], method: "GET", url: "https://", outputContract: { artifacts: [], requireEvidence: false } };
      case "join":
        return { kind: "template", id, dependsOn: definition.nodes.map((existing) => existing.id), template: "join", joinMode: "all" };
      case "jinja":
        return { kind: "template", id, dependsOn: [], template: "jinja", source: "" };
      case "json_extract":
        return { kind: "template", id, dependsOn: [], template: "json_extract", source: "" };
      case "if_else":
        return { kind: "if_else", id, dependsOn: [], branches: [{ id: "pass", label: "Pass", condition: "true" }], defaultBranchId: "else" };
      case "loop":
        return { kind: "loop", id, dependsOn: [], mode: "for_each", itemsExpr: "inputs.items", maxIterations: 5, bodyNodes: [{ kind: "template", id: "body", dependsOn: [], template: "jinja", source: "{{#loop.item#}}" }], outputContract: { artifacts: [], requireEvidence: false } };
      case "human_gate":
        return { kind: "human_gate", id, dependsOn: [], prompt: "Review upstream results and approve to continue.", reviewArtifacts: [], formFields: [] };
      case "subworkflow":
        return { kind: "subworkflow", id, dependsOn: [], workflowId: library.project[0]?.id ?? "", scope: "project", inputMapping: {} };
    }
  };
  const addPaletteItem = (item: WorkflowPaletteItem, position?: { x: number; y: number }) => {
    try {
      if (item.kind === "module") {
        const source = modules.find((module) => module.id === item.id);
        if (!source) throw new Error(t("workflows.canvas.errors.module"));
        const next = insertWorkflowModule(definition, source.definition, modulePredecessor || null);
        const added = next.nodes.slice(definition.nodes.length);
        const positions = { ...definition.canvas?.positions };
        const layout = layoutDag(added.map((node) => ({ ...node, dependsOn: node.dependsOn.filter((id) => added.some((candidate) => candidate.id === id)) })));
        for (const entry of layout.positions) positions[entry.node.id] = { x: (position?.x ?? 20) + entry.column * 260, y: (position?.y ?? (layoutDag(definition.nodes).ranks * 150 + 20)) + entry.rank * 150 };
        setDefinition({ ...next, canvas: { positions } }); setSelectedNode(added[0]?.id ?? null);
        setNotice(t("workflows.builder.moduleInserted", { name: source.definition.title }));
        return;
      }
      if (definition.nodes.length >= definition.limits.maxNodes) throw new Error(t("workflows.builder.nodeLimit"));
      const prefix = item.kind === "agent" ? "expert" : item.kind;
      const id = `${prefix}-${crypto.randomUUID().slice(0, 8)}`;
      const node = createPaletteNode(item.kind, id);
      const needsV2 = item.kind !== "agent" && item.kind !== "join";
      setDefinition({
        ...definition,
        schemaVersion: needsV2 ? 2 : definition.schemaVersion,
        nodes: [...definition.nodes, node],
        canvas: { positions: { ...definition.canvas?.positions, [id]: position ?? { x: definition.nodes.length % 2 * 260 + 20, y: Math.floor(definition.nodes.length / 2) * 150 + 20 } } },
      });
      setSelectedNode(id);
    } catch (reason) { setError(String(reason)); }
  };
  const dragPaletteItem = (event: DragEvent<HTMLElement>, item: WorkflowPaletteItem) => {
    setActivePaletteDragItem(item);
    try {
      event.dataTransfer.setData(WORKFLOW_PALETTE_TYPE, JSON.stringify(item));
      event.dataTransfer.setData("text/plain", JSON.stringify(item));
    } catch {
      // In-memory fallback activePaletteDragItem is also retained
    }
    event.dataTransfer.effectAllowed = "copy";
  };
  const endPaletteDrag = () => {
    setActivePaletteDragItem(null);
  };
  const updateNode = (index: number, node: WorkflowNode) => {
    const nodes = definition.nodes.map((item, itemIndex) => itemIndex === index ? node : item);
    if (layoutDag(nodes).invalid) { setError(t("workflows.canvas.errors.cycle")); return; }
    setDefinition({ ...definition, nodes });
  };
  const removeNode = (nodeId: string) => {
    const positions = Object.fromEntries(Object.entries(definition.canvas?.positions ?? {}).filter(([id]) => id !== nodeId));
    setDefinition({ ...definition, nodes: definition.nodes.filter((node) => node.id !== nodeId).map((node) => ({ ...node, dependsOn: node.dependsOn.filter((id) => id !== nodeId) })), canvas: { positions } });
    if (selectedNode === nodeId) setSelectedNode(null);
    if (modulePredecessor === nodeId) setModulePredecessor("");
  };

  const control = (command: WorkflowControl) => {
    if (!run) return;
    void act(async () => { await client.control(run.runId, command); });
  };
  const retryNode = (nodeId: string) => control({ kind: "retry", nodeId });
  const acknowledge = () => {
    if (acknowledging) control({ kind: "acknowledgeInterruption", nodeId: acknowledging });
    setAcknowledging(null);
  };

  const selectNode = (nodeId: string, area: "editor" | "run") => {
    setSelectedNode(nodeId);
    document.getElementById(`workflow-node-${area}-${nodeId}`)?.scrollIntoView({ behavior: window.matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth", block: "center" });
  };

  const showEngineDetails = Boolean(
    activeEngineStatus && (!activeEngineStatus.ready || activeEngineStatus.installationState === "installing" || activeEngineStatus.error),
  );
  const showAlerts = Boolean(error || notice || pendingAdmission || showEngineDetails);

  const switchDefaultEngine = (nextEngine: WorkflowEngineId) => {
    if (nextEngine === activeEngine || busy) return;
    void act(async () => {
      const updated = await client.setDefaultEngine(nextEngine);
      setEngine(updated);
      setNotice(
        t("workflows.engineSetup.switched", {
          engine: nextEngine === "langgraph" ? "LangGraph" : "EvoFlow",
          defaultValue: "Default workflow engine switched to {{engine}}.",
        }),
      );
    });
  };

  const activeTitle = view === "run" && run ? run.title : definition.title || t("workflows.editorTitle");
  const normalizedPaletteQuery = paletteQuery.trim().toLowerCase();
  const matchesPalette = (label: string, kind: string, hint: string) =>
    !normalizedPaletteQuery
    || label.toLowerCase().includes(normalizedPaletteQuery)
    || kind.toLowerCase().includes(normalizedPaletteQuery)
    || hint.toLowerCase().includes(normalizedPaletteQuery);
  const agentVisual = getPaletteKindVisual("agent", 14);
  const llmVisual = getPaletteKindVisual("llm", 14);
  const joinVisual = getPaletteKindVisual("join", 14);
  const showAgentItem = matchesPalette(t("workflows.addExpert"), "agent expert", t("workflows.builder.agentDesc"));
  const showLlmItem = matchesPalette(
    t("workflows.v2.llm", { defaultValue: "LLM" }),
    "llm model",
    t("workflows.studio.hintLlm", { defaultValue: "Direct structured LLM call" }),
  );
  const showJoinItem = matchesPalette(t("workflows.addJoin"), "join merge", t("workflows.builder.joinDesc"));

  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-hidden">
      {/* Unified Single-Row Top Bar (Editorial in Library, Sleek Studio Bar in Builder / Run) */}
      <header className="flex shrink-0 flex-wrap items-center justify-between gap-2.5 border-b border-border bg-surface/95 px-4 py-2 backdrop-blur-xs sm:px-5">
        <div className="flex min-w-0 items-center gap-2.5">
          {view === "library" ? (
            <>
              <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-xl bg-accent/10 text-accent">
                <GitBranch size={16} />
              </div>
              <div className="min-w-0">
                <div className="flex items-baseline gap-2.5">
                  <h1 className="font-serif text-lg leading-tight text-text sm:text-xl">{t("workflows.title")}</h1>
                  <p className="hidden max-w-lg truncate text-xs text-muted xl:block">{t("workflows.description")}</p>
                </div>
              </div>
              {definition.nodes.length > 0 && (
                <button
                  type="button"
                  className={cn(buttonClass, "ml-1 border-accent/40 bg-accent/5 py-1 text-xs text-accent hover:bg-accent/10")}
                  disabled={busy}
                  onClick={() => {
                    setView("builder");
                    setSelectedRun(null);
                  }}
                >
                  {t("workflows.builder.continue")}
                </button>
              )}
              <button
                type="button"
                className={cn(buttonClass, "py-1 text-xs")}
                disabled={busy}
                onClick={() => void act(refresh)}
              >
                <RefreshCw size={12} />
                <span className="hidden sm:inline">{t("workflows.refresh")}</span>
              </button>
              <button
                type="button"
                className={cn(buttonClass, "py-1 text-xs")}
                disabled={busy}
                onClick={() =>
                  void act(async () => {
                    const backup = await client.backup();
                    downloadJson(`workflow-backup-${backup.createdAt}.json`, backup);
                    setNotice(t("workflows.backupSaved", { path: backup.database.path }));
                  })
                }
              >
                {t("workflows.backup")}
              </button>
            </>
          ) : (
            <>
              <button
                type="button"
                className={cn(buttonClass, "rounded-full px-2.5 py-1 text-xs")}
                disabled={busy}
                onClick={() => {
                  setView("library");
                  setSelectedRun(null);
                }}
              >
                <ArrowLeft size={13} />
                <span className="hidden sm:inline">{t("workflows.library.back")}</span>
              </button>
              {view === "builder" && (
                <button
                  type="button"
                  onClick={() => setPaletteOpen((open) => !open)}
                  title={t("workflows.studio.togglePalette", { defaultValue: "Toggle component panel" })}
                  aria-label={t("workflows.studio.togglePalette", { defaultValue: "Toggle component panel" })}
                  className="hidden h-7 w-7 items-center justify-center rounded-lg border border-border bg-surface text-muted hover:bg-surface-2 hover:text-text lg:inline-flex"
                >
                  {paletteOpen ? <PanelLeftClose size={14} /> : <PanelLeftOpen size={14} />}
                </button>
              )}
              <span className="h-4 w-px bg-border hidden sm:inline-block" aria-hidden={true} />
              <div className="flex min-w-0 items-center gap-2">
                <h1 className="max-w-[200px] truncate font-serif text-base font-medium text-text sm:max-w-[280px]">
                  {activeTitle}
                </h1>
                {view === "builder" && (
                  <span className="hidden rounded-full border border-accent/25 bg-accent/10 px-2 py-0.5 text-[10px] font-medium text-accent md:inline-block">
                    {editing
                      ? t(editing.scope === "builtin" ? "workflows.editingBuiltin" : "workflows.editingProject")
                      : t("workflows.temporaryHint")}
                  </span>
                )}
              </div>
            </>
          )}
        </div>

        <div className="flex flex-wrap items-center gap-2">
          {/* Workspace Picker */}
          {view === "library" && (
            <div className="flex items-center gap-1.5">
              <label htmlFor={workspacePicker.workspaceSelectId} className="hidden shrink-0 text-xs font-medium text-muted sm:inline">
                {t("workflows.workspace")}
              </label>
              <select
                id={workspacePicker.workspaceSelectId}
                className="max-w-[200px] rounded-lg border border-border bg-surface px-2 py-1 text-xs text-text outline-none focus:border-accent"
                value={workspacePicker.requestedWorkspace}
                onChange={(event) => workspacePicker.setRequestedWorkspace(event.target.value)}
              >
                <option value="">{t("workflows.currentWorkspace", { path: workspacePicker.activeWorkspace ?? "" })}</option>
                {workspacePicker.projects.map((project) => <option key={project.id} value={project.path}>{project.name}</option>)}
              </select>
            </div>
          )}

          {/* Dual-Engine Switcher & Status Pill */}
          <section
            className="flex flex-wrap items-center gap-1.5"
            aria-label={t("workflows.engineSetup.title")}
          >
            <div
              role="group"
              aria-label={t("workflows.engineSetup.switchLabel", { defaultValue: "Default workflow engine" })}
              className="inline-flex rounded-full border border-border bg-surface-2/60 p-0.5 text-xs"
            >
              {ENGINE_OPTIONS.map(({ id: kind, label }) => {
                const selected = activeEngine === kind;
                const kindReady = engine?.engines?.[kind]?.ready ?? (engine?.engine === kind && engine.ready);
                return (
                  <button
                    key={kind}
                    type="button"
                    disabled={busy || activeEngineStatus?.installationState === "installing"}
                    aria-pressed={selected}
                    onClick={() => switchDefaultEngine(kind)}
                    className={cn(
                      "inline-flex items-center gap-1 rounded-full px-2.5 py-0.5 text-[11px] font-medium transition-colors disabled:opacity-50",
                      selected
                        ? "bg-surface text-text shadow-xs"
                        : "text-muted hover:text-text",
                    )}
                  >
                    <Cpu size={11} aria-hidden={true} />
                    <span>{label}</span>
                    <span
                      className={cn(
                        "h-1.5 w-1.5 rounded-full",
                        kindReady ? "bg-ok" : "bg-current opacity-40",
                      )}
                      aria-hidden={true}
                    />
                  </button>
                );
              })}
            </div>
            <div className="inline-flex items-center gap-1.5 rounded-full border border-border bg-surface px-2.5 py-0.5 text-[11px]">
              <span
                className={cn(
                  "h-1.5 w-1.5 rounded-full",
                  activeEngineStatus?.ready
                    ? "bg-ok"
                    : activeEngineStatus?.installationState === "installing"
                      ? "animate-pulse bg-warn"
                      : "bg-muted",
                )}
                aria-hidden={true}
              />
              <h2 className="hidden font-medium text-text xl:inline">
                {activeEngine === "langgraph"
                  ? t("workflows.engineSetup.langgraphTitle", { defaultValue: "LangGraph engine" })
                  : t("workflows.engineSetup.title")}
              </h2>
              <span role="status" className="text-muted">
                {activeEngineStatus?.ready
                  ? t("workflows.engineSetup.ready")
                  : activeEngineStatus?.installationState === "installing"
                    ? t("workflows.engineSetup.installing")
                    : t("workflows.engineSetup.unavailable")}
              </span>
            </div>
            {(!activeEngineStatus?.ready || activeEngineStatus?.installationState === "installing") && (
              <button
                type="button"
                className={cn(
                  buttonClass,
                  "rounded-full py-1 text-[11px]",
                  !activeEngineStatus?.ready && activeEngineStatus?.installationState !== "installing" && "border-accent/40 bg-accent/10 text-accent hover:bg-accent/15",
                )}
                disabled={busy || !activeEngineStatus || activeEngineStatus.ready || activeEngineStatus.installationState === "installing"}
                onClick={() => setInstallConfirmation(activeEngine)}
              >
                {activeEngine === "langgraph"
                  ? t("workflows.engineSetup.installLanggraph", { defaultValue: "Install LangGraph" })
                  : t("workflows.engineSetup.install")}
              </button>
            )}
          </section>

          {view === "builder" && (
            <>
              {validationResult && (
                <button
                  type="button"
                  onClick={() => setShowValidationDetails((prev) => !prev)}
                  className={cn(
                    "inline-flex items-center gap-1 rounded-full border px-2.5 py-1 text-[11px] font-medium transition-colors",
                    validationResult.valid
                      ? "border-ok/40 bg-ok/10 text-ok hover:bg-ok/15"
                      : "border-error/40 bg-error/10 text-error hover:bg-error/15",
                  )}
                >
                  {validationResult.valid ? <CheckCircle2 size={12} /> : <AlertCircle size={12} />}
                  <span>
                    {validationResult.valid
                      ? t("workflows.studio.validationValid", { defaultValue: "Valid" })
                      : t("workflows.studio.validationIssues", {
                          count: validationResult.errors.length,
                          defaultValue: "{{count}} issues",
                        })}
                  </span>
                </button>
              )}
              <span className="h-4 w-px bg-border hidden sm:inline-block" aria-hidden={true} />
              <button
                type="button"
                className={cn(buttonClass, "rounded-full px-3 py-1 text-xs")}
                disabled={busy || !validDefinition(definition)}
                onClick={() => void act(save)}
              >
                <Save size={12} />
                {t(editing?.scope === "builtin" ? "workflows.saveBuiltin" : "workflows.save")}
              </button>
              {builtinSource && editing?.scope !== "builtin" && (
                <button
                  type="button"
                  className={cn(buttonClass, "rounded-full px-3 py-1 text-xs")}
                  disabled={busy || !validDefinition(definition)}
                  onClick={() => void act(saveBuiltin)}
                >
                  {t("workflows.saveBuiltin")}
                </button>
              )}
              <button
                type="button"
                className="inline-flex items-center justify-center gap-1.5 rounded-full bg-accent px-3.5 py-1 text-xs font-medium text-accent-fg shadow-xs transition-all hover:bg-accent/90 disabled:cursor-not-allowed disabled:opacity-40"
                disabled={!canRun(definition)}
                onClick={() => runDefinition(definition)}
              >
                <Play size={12} />
                {t("workflows.runTemporary")}
              </button>
            </>
          )}
        </div>
      </header>

      {view === "builder" && showValidationDetails && validationResult && validationResult.errors.length > 0 && (
        <div role="region" aria-label={t("workflows.studio.validationDrawerTitle", { defaultValue: "Validation issues" })} className="shrink-0 space-y-1.5 border-b border-error/30 bg-error/5 px-4 py-2.5 text-xs sm:px-6">
          <div className="flex items-center justify-between">
            <span className="font-medium text-error">
              {t("workflows.studio.validationIssues", {
                count: validationResult.errors.length,
                defaultValue: "{{count}} issues",
              })}
            </span>
            <button type="button" onClick={() => setShowValidationDetails(false)} className="text-muted hover:text-text">
              <X size={13} />
            </button>
          </div>
          <ul className="space-y-1">
            {validationResult.errors.map((issue, idx) => {
              const matchedNode = definition.nodes.find((candidate) => issue.includes(candidate.id));
              return (
                <li key={idx}>
                  {matchedNode ? (
                    <button
                      type="button"
                      onClick={() => {
                        setSelectedNode(matchedNode.id);
                        setBuilderPane("properties");
                      }}
                      className="text-left text-text underline-offset-2 hover:underline"
                    >
                      {issue}
                    </button>
                  ) : (
                    <span className="text-text">{issue}</span>
                  )}
                </li>
              );
            })}
          </ul>
        </div>
      )}

      {/* Slim Conditional Status / Alert / Install Progress Strip */}
      {showAlerts && (
        <div className="shrink-0 space-y-2 border-b border-border bg-surface px-4 py-2.5 sm:px-6">
          {showEngineDetails && activeEngineStatus && (
            <div className="flex flex-wrap items-center gap-x-4 gap-y-1.5 text-xs text-muted">
              {!activeEngineStatus.ready && (
                <span>
                  {activeEngine === "langgraph"
                    ? t("workflows.engineSetup.langgraphEditAvailable", { defaultValue: "You can edit, preview, and save workflows now. Running requires the LangGraph Python runtime." })
                    : t("workflows.engineSetup.editAvailable")}
                </span>
              )}
              {activeEngineStatus.installationPhase && (
                <span>
                  {t("workflows.engineSetup.phase", {
                    phase: t(`workflows.engineSetup.phases.${activeEngineStatus.installationPhase}`, {
                      defaultValue: activeEngineStatus.installationPhase,
                    }),
                  })}
                </span>
              )}
              {activeEngineStatus.sourceRevision && (
                <span className="font-mono text-[10px]">
                  {t("workflows.engineSetup.source", { revision: activeEngineStatus.sourceRevision })}
                </span>
              )}
              {activeEngineStatus.packageVersion && (
                <span>
                  {activeEngine === "langgraph"
                    ? t("workflows.engineSetup.langgraphVersion", {
                        version: activeEngineStatus.packageVersion,
                        python: activeEngineStatus.pythonVersion ?? "?",
                        defaultValue: "LangGraph {{version}} · Python {{python}}",
                      })
                    : t("workflows.engineSetup.version", {
                        version: activeEngineStatus.packageVersion,
                        python: activeEngineStatus.pythonVersion ?? "?",
                      })}
                </span>
              )}
              {activeEngineStatus.error && <span className="text-warn">{activeEngineStatus.error}</span>}
              {activeEngineStatus.downloadedBytes != null && activeEngineStatus.totalBytes != null && activeEngineStatus.totalBytes > 0 && (
                <div className="flex w-full items-center gap-3 pt-1">
                  <progress
                    className="h-1.5 flex-1 accent-accent"
                    aria-label={t("workflows.engineSetup.downloadProgress")}
                    value={activeEngineStatus.downloadedBytes}
                    max={activeEngineStatus.totalBytes}
                  />
                  <span className="shrink-0 font-mono text-[10px]">
                    {t("workflows.engineSetup.downloadBytes", {
                      downloaded: (activeEngineStatus.downloadedBytes / 1_000_000).toFixed(1),
                      total: (activeEngineStatus.totalBytes / 1_000_000).toFixed(1),
                    })}
                  </span>
                </div>
              )}
            </div>
          )}
          {error && (
            <p role="alert" className="break-words rounded-input border border-error/30 bg-error/5 px-3 py-2 text-xs text-error">
              {error}
            </p>
          )}
          {notice && (
            <p role="status" className="break-words text-xs text-muted">
              {notice}
            </p>
          )}
          {pendingAdmission && (
            <div role="status" className="flex flex-wrap items-center justify-between gap-2 rounded-input border border-accent/30 bg-accent/5 px-3 py-2">
              <p className="text-xs text-muted">{t("workflows.pendingAdmission")}</p>
              <button
                type="button"
                className={cn(buttonClass, "py-1 text-xs")}
                disabled={busy || !activeEngineStatus?.ready}
                onClick={() => void act(() => admit(pendingAdmission))}
              >
                {t("workflows.reconcileStart")}
              </button>
            </div>
          )}
        </div>
      )}

      {/* Main Content Area */}
      <main className="flex min-h-0 flex-1 flex-col overflow-hidden">
        {view === "run" && run ? (
          <div className="flex-1 overflow-y-auto px-4 py-5 sm:px-6">
            <section className="mx-auto max-w-[1280px] space-y-4">
              <div className="rounded-card border border-border bg-surface p-5 shadow-xs">
                <div className="flex flex-wrap items-start justify-between gap-2">
                  <h2 className="min-w-0 break-words font-serif text-xl text-text">{run.title}</h2>
                  <span className="rounded-full bg-surface-2 px-2.5 py-1 text-xs font-medium text-text">
                    {t(`workflows.status.${run.status}`)}
                  </span>
                </div>
                <p className="mt-2 whitespace-pre-wrap break-words text-sm text-muted">{run.goal}</p>
                <div className="mt-3 flex flex-wrap items-center gap-x-4 gap-y-1 text-xs text-muted">
                  <span className="break-all font-mono text-[11px]">{run.runId}</span>
                  {run.thermalCompletion && (
                    <Link className="text-accent hover:underline" to={`/live/${encodeURIComponent(run.thermalCompletion.sessionId)}`}>
                      {t("workflows.openThermalConversation")}
                    </Link>
                  )}
                  <span className="inline-flex items-center gap-1 rounded-full border border-border bg-surface-2/60 px-2 py-0.5 text-[11px] text-text">
                    <Cpu size={11} className="text-accent" aria-hidden={true} />
                    {t("workflows.engine", { engine: run.engine })}
                  </span>
                  <span>{t("workflows.assignments", { count: run.assignmentsStarted, max: run.limits.maxAssignments })}</span>
                  <span>
                    {t("workflows.runProgress", {
                      done: run.nodes.filter((n) => n.status === "complete").length,
                      total: run.nodes.length,
                      defaultValue: "{{done}} / {{total}} nodes complete",
                    })}
                  </span>
                </div>
                {run.nodes.length > 0 && (
                  <div className="mt-2.5 h-1.5 w-full overflow-hidden rounded-full bg-surface-2">
                    <div
                      className={cn(
                        "h-full transition-all",
                        run.status === "failed"
                          ? "bg-error"
                          : run.status === "complete"
                            ? "bg-ok"
                            : "bg-accent",
                      )}
                      style={{
                        width: `${Math.round(
                          (run.nodes.filter((n) => n.status === "complete").length / run.nodes.length) * 100,
                        )}%`,
                      }}
                    />
                  </div>
                )}
                {run.schedulerError && (
                  <p role="alert" className="mt-2 break-words text-xs text-error">
                    {run.schedulerError}
                  </p>
                )}
                <p className="mt-2 text-xs text-muted">{t("workflows.pauseHint")}</p>
                <div className="mt-4 flex flex-wrap gap-2">
                  <button
                    className={buttonClass}
                    disabled={busy || run.control !== "running" || ["complete", "cancelled", "failed"].includes(run.status)}
                    onClick={() => control({ kind: "pause" })}
                  >
                    {t("workflows.pause")}
                  </button>
                  <button
                    className={buttonClass}
                    disabled={busy || run.control !== "paused" || ["complete", "failed", "cancelled", "recovery_required"].includes(run.status)}
                    onClick={() => control({ kind: "resume" })}
                  >
                    {t("workflows.resume")}
                  </button>
                  <button
                    className={buttonClass}
                    disabled={busy || ["complete", "cancelled", "failed"].includes(run.status)}
                    onClick={() => control({ kind: "cancel" })}
                  >
                    {t("workflows.cancel")}
                  </button>
                  <button
                    className={buttonClass}
                    disabled={busy}
                    onClick={() =>
                      void act(async () => {
                        downloadJson(`workflow-${run.runId}.json`, await client.export(run.runId));
                      })
                    }
                  >
                    {t("workflows.export")}
                  </button>
                  {run.thermalCompletion ? (
                    <button
                      className={buttonClass}
                      disabled={busy || !activeEngineStatus?.ready || !["complete", "failed", "cancelled"].includes(run.status)}
                      onClick={() => void act(() => restartThermalRun(run.runId))}
                    >
                      {t("workflows.restartThermalResearch")}
                    </button>
                  ) : (
                    <button
                      className={buttonClass}
                      disabled={busy || !readyToEditAgain(run)}
                      onClick={() => void act(editRun)}
                    >
                      {t("workflows.editAndRerun")}
                    </button>
                  )}
                </div>
              </div>
              <figure aria-label={t("workflows.dag.runTitle")} className="min-w-0 overflow-hidden rounded-card border border-border bg-surface">
                <figcaption className="flex flex-wrap items-center gap-2 border-b border-border px-4 py-2.5">
                  <GitBranch size={14} className="text-accent" aria-hidden={true} />
                  <span className="min-w-0 flex-1 text-xs font-medium text-text">{t("workflows.dag.runTitle")}</span>
                  <span className="text-[10px] text-muted">{t("workflows.dag.nodeCount", { count: run.nodes.length })}</span>
                </figcaption>
                <div className="h-[380px] w-full">
                  <WorkflowCanvas
                    definition={{
                      ...definition,
                      title: run.title,
                      goal: run.goal,
                      limits: run.limits,
                      nodes: run.nodes.map((execution) => execution.node),
                    }}
                    executions={run.nodes}
                    selectedNode={selectedNode}
                    disabled={true}
                    onChange={() => {}}
                    onSelectNode={(id) => {
                      if (id) selectNode(id, NODE_AREAS.run);
                    }}
                    onAdd={() => {}}
                    onError={() => {}}
                  />
                </div>
              </figure>
              <div className="grid gap-4 lg:grid-cols-2">
                {run.nodes.map((execution) => (
                  <NodeReceipt
                    key={execution.node.id}
                    execution={execution}
                    busy={busy}
                    paused={run.control === "paused"}
                    canRetry={run.control !== "cancelled" && execution.attempts.length < run.limits.maxAttempts}
                    onRetry={() => retryNode(execution.node.id)}
                    onAcknowledge={() => setAcknowledging(execution.node.id)}
                    onReply={(requestId, sessionId, reply) =>
                      void act(async () => {
                        const native = getClient();
                        if (!native) throw new Error(t("workflows.nativeRequired"));
                        const pending = await native.listPermissions(sessionId);
                        if (!pending.some((item) => item.requestId === requestId && item.sessionId === sessionId)) {
                          throw new Error(t("workflows.approvalUnavailable"));
                        }
                        await native.replyPermission(requestId, reply);
                      })
                    }
                    onReplyHost={(requestId, approved, payload, leaseScope) =>
                      void act(async () => {
                        await client.replyApproval({
                          runId: run.runId,
                          nodeId: execution.node.id,
                          requestId,
                          approved,
                          payload,
                          ...(leaseScope ? { leaseScope } : {}),
                        });
                      })
                    }
                  />
                ))}
              </div>
              <section className="rounded-card border border-border bg-surface p-4">
                <h3 className="mb-3 text-sm font-medium text-text">{t("workflows.events")}</h3>
                <ol className="max-h-72 space-y-2 overflow-y-auto">
                  {events.map((event) => (
                    <li key={event.sequence} className="break-words text-xs text-muted">
                      <span className="mr-2 font-mono text-text">{event.sequence}</span>
                      {event.nodeId && <span className="mr-2 font-mono">{event.nodeId}</span>}
                      {event.message}
                    </li>
                  ))}
                </ol>
              </section>
            </section>
          </div>
        ) : view === "builder" ? (
          <section id="workflow-editor" className="flex min-h-0 flex-1 flex-col overflow-y-auto lg:overflow-hidden">
            {/* Mobile Studio Tab Switcher */}
            <div className="flex shrink-0 border-b border-border bg-surface-2/40 px-4 py-1.5 lg:hidden">
              <div className="inline-flex w-full rounded-lg border border-border bg-surface p-0.5 text-xs">
                {BUILDER_PANES.map((pane) => (
                  <button
                    key={pane}
                    type="button"
                    onClick={() => setBuilderPane(pane)}
                    className={cn(
                      "flex-1 rounded-md px-2 py-1 font-medium transition-colors",
                      builderPane === pane ? "bg-accent text-accent-fg shadow-xs" : "text-muted hover:text-text",
                    )}
                  >
                    {pane === "palette"
                      ? t("workflows.builder.palette")
                      : pane === "canvas"
                        ? t("workflows.canvas.title")
                        : t("workflows.builder.properties")}
                  </button>
                ))}
              </div>
            </div>

            <fieldset disabled={busy} className="flex min-h-0 flex-1 flex-col">
              <div
                className={cn(
                  "grid min-h-0 flex-1",
                  paletteOpen
                    ? "lg:grid-cols-[256px_minmax(0,1fr)_350px] xl:grid-cols-[268px_minmax(0,1fr)_380px]"
                    : "lg:grid-cols-[0px_minmax(0,1fr)_350px] xl:grid-cols-[0px_minmax(0,1fr)_380px]",
                )}
              >
                {/* Left Dock: Dify / n8n Categorized & Searchable Node Drawer */}
                <aside
                  className={cn(
                    "space-y-3 border-b border-border bg-surface/85 p-3 lg:overflow-y-auto lg:border-b-0 lg:border-r",
                    builderPane !== "palette" && "hidden lg:block",
                    !paletteOpen && "lg:hidden",
                  )}
                >
                  <div className="space-y-2">
                    <div className="flex items-center justify-between">
                      <h2 className="flex items-center gap-1.5 text-[11px] font-semibold uppercase tracking-wider text-muted">
                        <Box size={13} className="text-accent" />
                        {t("workflows.builder.palette")}
                      </h2>
                      <span className="rounded-full bg-surface-2 px-1.5 py-0.5 font-mono text-[10px] text-muted">12</span>
                    </div>
                    <div className="relative">
                      <Search size={12} className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-muted" aria-hidden={true} />
                      <input
                        type="search"
                        aria-label={t("workflows.studio.searchPalette", { defaultValue: "Search nodes" })}
                        placeholder={t("workflows.studio.searchPalettePlaceholder", { defaultValue: "Filter components…" })}
                        value={paletteQuery}
                        onChange={(e) => setPaletteQuery(e.target.value)}
                        className="w-full rounded-lg border border-border bg-surface-2/50 py-1.5 pl-7 pr-6 text-xs text-text outline-none placeholder:text-muted focus:border-accent focus:bg-surface"
                      />
                      {paletteQuery && (
                        <button
                          type="button"
                          onClick={() => setPaletteQuery("")}
                          aria-label={t("workflows.library.clearSearch", { defaultValue: "Clear filter" })}
                          className="absolute right-2 top-1/2 -translate-y-1/2 text-muted hover:text-text"
                        >
                          <X size={11} />
                        </button>
                      )}
                    </div>
                  </div>

                  {/* Primary AI & Orchestration Nodes */}
                  <div className="space-y-1.5">
                    <p className="px-0.5 text-[10px] font-semibold uppercase tracking-wider text-muted">
                      {t("workflows.studio.groupAi", { defaultValue: "AI & specialists" })}
                    </p>
                    {showAgentItem && (
                      <div
                        draggable={!busy}
                        onDragStart={(e) => dragPaletteItem(e, { kind: "agent" })}
                        onDragEnd={endPaletteDrag}
                        onClick={() => {
                          if (!busy) addPaletteItem({ kind: "agent" });
                        }}
                        style={{ WebkitUserDrag: "element" } as CSSProperties}
                        className={cn(
                          "group flex items-center gap-2.5 rounded-xl border border-border bg-surface px-2.5 py-2 shadow-2xs transition-all",
                          !busy ? "cursor-grab hover:border-accent/50 hover:shadow-xs active:cursor-grabbing" : "cursor-not-allowed opacity-50",
                        )}
                      >
                        <div style={agentVisual.iconBoxStyle} className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg" aria-hidden={true}>
                          <Bot size={14} />
                        </div>
                        <div className="min-w-0 flex-1">
                          <button
                            type="button"
                            draggable={!busy}
                            disabled={busy}
                            aria-label={t("workflows.addExpert")}
                            onDragStart={(e) => dragPaletteItem(e, { kind: "agent" })}
                            onDragEnd={endPaletteDrag}
                            onClick={(e) => {
                              e.stopPropagation();
                              addPaletteItem({ kind: "agent" });
                            }}
                            className="block w-full text-left text-xs font-medium text-text group-hover:text-accent focus-visible:outline-none"
                          >
                            {t("workflows.addExpert")}
                          </button>
                          <p className="truncate text-[10px] text-muted">{t("workflows.builder.agentDesc")}</p>
                        </div>
                        <GripVertical size={12} className="shrink-0 text-muted/40 group-hover:text-muted" aria-hidden={true} />
                      </div>
                    )}
                    {showLlmItem && (
                      <button
                        type="button"
                        aria-label={t("workflows.v2.llm", { defaultValue: "LLM" })}
                        draggable={!busy}
                        disabled={busy}
                        onDragStart={(e) => dragPaletteItem(e, { kind: "llm" })}
                        onDragEnd={endPaletteDrag}
                        onClick={() => addPaletteItem({ kind: "llm" })}
                        style={{ WebkitUserDrag: "element" } as CSSProperties}
                        className="group flex w-full items-center gap-2.5 rounded-xl border border-border bg-surface px-2.5 py-2 text-left shadow-2xs transition-all hover:border-accent/50 hover:shadow-xs disabled:opacity-40"
                      >
                        <span style={llmVisual.iconBoxStyle} className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg" aria-hidden={true}>
                          {llmVisual.icon}
                        </span>
                        <span className="min-w-0 flex-1">
                          <span className="block truncate text-xs font-medium text-text group-hover:text-accent">
                            {t("workflows.v2.llm", { defaultValue: "LLM" })}
                          </span>
                          <span className="block truncate text-[10px] text-muted">
                            {t("workflows.studio.hintLlm", { defaultValue: "Direct structured LLM call" })}
                          </span>
                        </span>
                        <GripVertical size={12} className="shrink-0 text-muted/40 group-hover:text-muted" aria-hidden={true} />
                      </button>
                    )}
                    {showJoinItem && (
                      <div
                        draggable={!busy}
                        onDragStart={(e) => dragPaletteItem(e, { kind: "join" })}
                        onDragEnd={endPaletteDrag}
                        onClick={() => {
                          if (!busy) addPaletteItem({ kind: "join" });
                        }}
                        style={{ WebkitUserDrag: "element" } as CSSProperties}
                        className={cn(
                          "group flex items-center gap-2.5 rounded-xl border border-border bg-surface px-2.5 py-2 shadow-2xs transition-all",
                          !busy ? "cursor-grab hover:border-ok/50 hover:shadow-xs active:cursor-grabbing" : "cursor-not-allowed opacity-50",
                        )}
                      >
                        <div style={joinVisual.iconBoxStyle} className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg" aria-hidden={true}>
                          <GitMerge size={14} />
                        </div>
                        <div className="min-w-0 flex-1">
                          <button
                            type="button"
                            draggable={!busy}
                            disabled={busy}
                            aria-label={t("workflows.addJoin")}
                            onDragStart={(e) => dragPaletteItem(e, { kind: "join" })}
                            onDragEnd={endPaletteDrag}
                            onClick={(e) => {
                              e.stopPropagation();
                              addPaletteItem({ kind: "join" });
                            }}
                            className="block w-full text-left text-xs font-medium text-text group-hover:text-ok focus-visible:outline-none"
                          >
                            {t("workflows.addJoin")}
                          </button>
                          <p className="truncate text-[10px] text-muted">{t("workflows.builder.joinDesc")}</p>
                        </div>
                        <GripVertical size={12} className="shrink-0 text-muted/40 group-hover:text-muted" aria-hidden={true} />
                      </div>
                    )}
                  </div>

                  {/* Categorized Hybrid Nodes */}
                  {PALETTE_GROUPS.map((group) => {
                    const visibleItems = group.items.filter((item) =>
                      matchesPalette(
                        t(item.labelKey, { defaultValue: item.defaultLabel }),
                        item.kind,
                        t(item.hintKey, { defaultValue: item.defaultHint }),
                      ),
                    );
                    if (visibleItems.length === 0) return null;
                    return (
                      <div key={group.id} className="space-y-1.5">
                        <p className="px-0.5 text-[10px] font-semibold uppercase tracking-wider text-muted">
                          {t(group.labelKey, { defaultValue: group.defaultLabel })}
                        </p>
                        <div className="space-y-1.5">
                          {visibleItems.map((item) => {
                            const visual = getPaletteKindVisual(item.kind, 14);
                            return (
                              <button
                                key={item.kind}
                                type="button"
                                aria-label={t(item.labelKey, { defaultValue: item.defaultLabel })}
                                draggable={!busy}
                                disabled={busy}
                                onDragStart={(e) => dragPaletteItem(e, { kind: item.kind })}
                                onDragEnd={endPaletteDrag}
                                onClick={() => addPaletteItem({ kind: item.kind })}
                                style={{ WebkitUserDrag: "element" } as CSSProperties}
                                className="group flex w-full items-center gap-2.5 rounded-xl border border-border bg-surface px-2.5 py-2 text-left shadow-2xs transition-all hover:border-accent/50 hover:shadow-xs disabled:opacity-40"
                              >
                                <span style={visual.iconBoxStyle} className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg" aria-hidden={true}>
                                  {visual.icon}
                                </span>
                                <span className="min-w-0 flex-1">
                                  <span className="block truncate text-xs font-medium text-text group-hover:text-accent">
                                    {t(item.labelKey, { defaultValue: item.defaultLabel })}
                                  </span>
                                  <span className="block truncate text-[10px] text-muted">
                                    {t(item.hintKey, { defaultValue: item.defaultHint })}
                                  </span>
                                </span>
                                <GripVertical size={12} className="shrink-0 text-muted/40 group-hover:text-muted" aria-hidden={true} />
                              </button>
                            );
                          })}
                        </div>
                      </div>
                    );
                  })}

                  {/* Reusable Modules Box */}
                  <div className="space-y-2 rounded-xl border border-border bg-surface-2/35 p-2.5">
                    <p className="text-[10px] font-semibold uppercase tracking-wider text-muted">
                      {t("workflows.builder.module")}
                    </p>
                    <Field label={t("workflows.builder.module")}>
                      <select
                        className={cn(inputClass, "py-1 text-xs")}
                        value={moduleId}
                        onChange={(event) => setModuleId(event.target.value)}
                      >
                        {modules.map((module) => (
                          <option key={module.id} value={module.id}>
                            {module.definition.title}
                          </option>
                        ))}
                      </select>
                    </Field>
                    <Field label={t("workflows.builder.predecessor")}>
                      <select
                        className={cn(inputClass, "py-1 text-xs")}
                        value={modulePredecessor}
                        onChange={(event) => setModulePredecessor(event.target.value)}
                      >
                        <option value="">{t("workflows.builder.parallel")}</option>
                        {definition.nodes.map((node) => (
                          <option key={node.id} value={node.id}>
                            {node.id}
                          </option>
                        ))}
                      </select>
                    </Field>
                    <button
                      type="button"
                      draggable={!busy}
                      disabled={busy}
                      onDragStart={(event) => dragPaletteItem(event, { kind: "module", id: moduleId })}
                      onDragEnd={endPaletteDrag}
                      onClick={() => addPaletteItem({ kind: "module", id: moduleId })}
                      style={{ WebkitUserDrag: "element" } as CSSProperties}
                      className={cn(
                        buttonClass,
                        "w-full cursor-grab select-none justify-center gap-1.5 py-1.5 text-xs hover:border-accent/50 active:cursor-grabbing",
                      )}
                    >
                      <Layers size={13} className="text-accent" aria-hidden={true} />
                      <span>{t("workflows.builder.insertModule")}</span>
                    </button>
                  </div>
                </aside>

                {/* Center Area: Edge-to-Edge Full-Viewport Interactive DAG Canvas */}
                <div className={cn("flex min-h-[480px] min-w-0 flex-col bg-bg lg:flex lg:min-h-0", builderPane !== "canvas" && "hidden")}>
                  <WorkflowCanvas
                    key={canvasGeneration}
                    definition={definition}
                    selectedNode={selectedNode}
                    pinnedNodeIds={Object.keys(pinnedOutputs)}
                    disabled={busy}
                    onChange={setDefinition}
                    onSelectNode={setSelectedNode}
                    onAdd={addPaletteItem}
                    onError={setError}
                  />
                </div>

                {/* Right Dock: Context-Aware Dify Inspector & AI Composer */}
                <aside className={cn("space-y-3 border-t border-border bg-surface/85 p-3.5 lg:block lg:overflow-y-auto lg:border-l lg:border-t-0", builderPane !== "properties" && "hidden")}>
                  {/* Node Properties Section */}
                  {selectedNode ? (
                    <div className="space-y-2.5">
                      <div className="flex items-center justify-between px-0.5">
                        <h2 className="flex items-center gap-1.5 text-[11px] font-semibold uppercase tracking-wider text-muted">
                          <SlidersHorizontal size={12} className="text-accent" />
                          {t("workflows.builder.properties")}
                        </h2>
                        <button
                          type="button"
                          onClick={() => setSelectedNode(null)}
                          className="rounded-md px-1.5 py-0.5 text-[11px] font-medium text-muted hover:bg-surface-2 hover:text-text"
                        >
                          {t("workflows.builder.collapseNode", { defaultValue: "Deselect" })}
                        </button>
                      </div>
                      {definition.nodes.map((node, index) =>
                        node.id === selectedNode ? (
                          <NodeEditor
                            key={node.id}
                            node={node}
                            nodes={definition.nodes}
                            definition={definition}
                            experts={experts}
                            models={models}
                            capabilities={capabilities}
                            pinnedOutputs={pinnedOutputs}
                            onTogglePin={(nodeId, output) => {
                              setPinnedOutputs((prev) => {
                                const next = { ...prev };
                                if (output) next[nodeId] = output;
                                else delete next[nodeId];
                                return next;
                              });
                            }}
                            onTestNode={(nodeId, approved) =>
                              typeof client.testNode === "function"
                                ? client.testNode({
                                    definition,
                                    nodeId,
                                    inputs: {},
                                    priorOutputs: pinnedOutputs,
                                    approved,
                                  })
                                : Promise.reject(new Error(t("workflows.hostRequired")))
                            }
                            onChange={(value) => updateNode(index, value)}
                            onRemove={() => removeNode(node.id)}
                            savedWorkflows={[...library.project, ...library.builtin]}
                          />
                        ) : null,
                      )}
                    </div>
                  ) : (
                    <div className="flex items-center gap-3 rounded-2xl border border-dashed border-border bg-surface-2/40 p-3.5">
                      <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-xl bg-accent/10 text-accent">
                        <SlidersHorizontal size={15} />
                      </div>
                      <div className="min-w-0">
                        <h2 className="text-xs font-semibold text-text">{t("workflows.builder.properties")}</h2>
                        <p className="mt-0.5 text-[11px] leading-snug text-muted">{t("workflows.builder.selectNode")}</p>
                      </div>
                    </div>
                  )}

                  {/* Workflow Definition & Limits */}
                  <div className="space-y-2.5 rounded-2xl border border-border bg-surface p-3.5 shadow-2xs">
                    <h3 className="text-[11px] font-semibold uppercase tracking-wider text-muted">
                      {t("workflows.builder.definitionSection", { defaultValue: "Workflow settings" })}
                    </h3>
                    <Field label={t("workflows.name")}>
                      <input
                        className={cn(inputClass, "py-1.5 text-xs")}
                        value={definition.title}
                        onChange={(event) => {
                          setDefinition((current) => ({ ...current, title: event.target.value }));
                        }}
                      />
                    </Field>
                    <Field label={t("workflows.goal")}>
                      <textarea
                        className={cn(inputClass, "py-1.5 text-xs")}
                        rows={2}
                        value={definition.goal}
                        onChange={(event) => {
                          setDefinition((current) => ({ ...current, goal: event.target.value }));
                        }}
                      />
                    </Field>
                    <div className="grid grid-cols-2 gap-2 border-t border-border-faint pt-2.5">
                      {LIMIT_FIELDS.map(([key, min, max]) => (
                        <Field key={key} label={t(`workflows.limits.${key}`)}>
                          <input
                            type="number"
                            className={cn(inputClass, "py-1 text-xs")}
                            min={min}
                            max={max}
                            value={definition.limits[key]}
                            onChange={(event) => {
                              setDefinition((current) => ({
                                ...current,
                                limits: { ...current.limits, [key]: Number(event.target.value) },
                              }));
                            }}
                          />
                        </Field>
                      ))}
                    </div>
                    <div className="border-t border-border-faint pt-2.5">
                      <InputSchemaEditor
                        title={t("workflows.studio.inputsSchemaTitle", { defaultValue: "Workflow inputs (Start)" })}
                        fields={definition.inputsSchema ?? []}
                        onChange={(fields) =>
                          setDefinition((current) => ({
                            ...current,
                            schemaVersion: fields.length > 0 ? 2 : current.schemaVersion,
                            inputsSchema: fields,
                          }))
                        }
                      />
                    </div>
                    <p className="text-[10px] leading-relaxed text-muted">{t("workflows.budgetHint")}</p>
                  </div>

                  {/* AI Workflow Generation */}
                  <section
                    className="min-w-0 space-y-2.5 rounded-2xl border border-accent/25 bg-accent/5 p-3.5"
                    aria-label={t("workflows.generation.title")}
                  >
                    <div className="flex items-center gap-1.5 text-accent">
                      <Sparkles size={14} />
                      <h3 className="text-xs font-semibold text-text">{t("workflows.generation.title")}</h3>
                    </div>
                    <p className="text-[11px] leading-relaxed text-muted">{t("workflows.generation.hint")}</p>
                    <Field label={t("workflows.generation.goal")}>
                      <textarea
                        className={cn(inputClass, "bg-surface py-1.5 text-xs")}
                        rows={2}
                        maxLength={30000}
                        value={generationGoal}
                        onChange={(event) => setGenerationGoal(event.target.value)}
                      />
                    </Field>
                    <button
                      type="button"
                      className={cn(buttonClass, "w-full justify-center border-accent/35 py-1.5 text-xs text-accent hover:bg-accent/10")}
                      disabled={!generationGoal.trim()}
                      onClick={generate}
                    >
                      <Sparkles size={12} />
                      {generating ? t("workflows.generation.generating") : t("workflows.generation.generate")}
                    </button>
                    {generating && (
                      <p role="status" className="text-xs text-muted">
                        {t("workflows.generation.waiting")}
                      </p>
                    )}
                  </section>

                  {experts.length === 0 && <p className="text-xs text-muted">{t("workflows.noExperts")}</p>}
                  {missingExperts.length > 0 && (
                    <p
                      role="alert"
                      className="rounded-xl border border-warn/30 bg-warn/5 p-3 text-xs leading-relaxed text-warn"
                    >
                      {t("workflows.templates.resolveMissing", { experts: missingExperts.join(", ") })}
                    </p>
                  )}
                  <p className="text-[11px] leading-relaxed text-muted">{t("workflows.executionSnapshotHint")}</p>
                </aside>
              </div>
            </fieldset>
          </section>
        ) : (
          /* Library View: Wide 2-Column Layout */
          <div className="flex-1 overflow-y-auto px-4 py-5 sm:px-6">
            <div className="mx-auto grid max-w-[1440px] gap-6 lg:grid-cols-[minmax(0,1fr)_340px] xl:grid-cols-[minmax(0,1fr)_380px]">
              {/* Main Library Area */}
              <div className="min-w-0">
                <form className="mb-4 space-y-2 rounded-card border border-border bg-surface p-4" onSubmit={(event) => {
                  event.preventDefault();
                  if (!thermalGoal.trim() || busy) return;
                  void act(async () => {
                    const sessionId = await client.beginThermalResearch(thermalGoal.trim());
                    navigate(`/live/${encodeURIComponent(sessionId)}`);
                  });
                }}>
                  <label htmlFor="thermal-research-goal" className="block text-sm font-medium text-text">
                    {t("workflows.thermalResearchGoal")}
                  </label>
                  <textarea id="thermal-research-goal" maxLength={4000} className={inputClass} value={thermalGoal}
                    onChange={(event) => setThermalGoal(event.target.value)} />
                  <button type="submit" className={buttonClass} disabled={busy || !thermalGoal.trim()}>
                    {t("workflows.beginThermalResearch")}
                  </button>
                </form>
                <WorkflowLibrary
                  builtin={builtins}
                  project={library.project}
                  busy={busy}
                  loaded={loaded}
                  canRun={canRun}
                  onEdit={loadEntry}
                  onRun={runDefinition}
                  onPromote={(saved) =>
                    void act(async () => {
                      await client.promote(saved.id, saved.version);
                      setNotice(t("workflows.promoted"));
                    })
                  }
                  onNewWorkflow={newWorkflow}
                />
              </div>

              {/* Right Sidebar: Recent Runs + Workspace Info */}
              <aside className="space-y-4">
                <section className="space-y-3 rounded-card border border-border bg-surface p-4 shadow-xs">
                  <div className="flex items-center justify-between gap-2 border-b border-border pb-2.5">
                    <h2 className="flex items-center gap-1.5 text-sm font-medium text-text">
                      <Clock size={14} className="text-accent" />
                      {t("workflows.runs")}
                    </h2>
                    <span className="rounded-full bg-surface-2 px-2 py-0.5 font-mono text-[10px] text-muted">
                      {filteredRuns.length}
                    </span>
                  </div>
                  <div className="flex flex-wrap gap-1">
                    {RUN_FILTER_KEYS.map((tab) => (
                      <button
                        key={tab}
                        type="button"
                        onClick={() => setRunFilter(tab)}
                        className={cn(
                          "rounded-full border px-2 py-0.5 text-[10px] font-medium transition-colors",
                          runFilter === tab
                            ? "border-accent/40 bg-accent/10 text-accent"
                            : "border-border bg-surface-2/40 text-muted hover:text-text",
                        )}
                      >
                        {t(`workflows.runFilters.${tab}`, {
                          defaultValue:
                            tab === "all" ? "All" : tab === "active" ? "Active" : tab === "attention" ? "Attention" : "Done",
                        })}
                      </button>
                    ))}
                  </div>
                  {loaded && filteredRuns.length === 0 && <p className="py-4 text-center text-xs text-muted">{t("workflows.noRuns")}</p>}
                  <div className="space-y-2">
                    {filteredRuns.map((item) => {
                      const doneNodes = item.nodes.filter((n) => n.status === "complete" || n.status === "skipped").length;
                      return (
                        <div key={item.runId} className="space-y-1 rounded-input border border-border/80 bg-surface-2/20 p-1.5">
                          <button
                            disabled={busy}
                            className={cn(buttonClass, "w-full min-w-0 justify-between border-0 bg-surface py-2 text-left text-xs shadow-xs")}
                            onClick={() => {
                              setSelectedRun(item.runId);
                              setView("run");
                            }}
                          >
                            <span className="flex min-w-0 items-center gap-2">
                              <span
                                className={cn(
                                  "h-2 w-2 shrink-0 rounded-full",
                                  item.status === "complete"
                                    ? "bg-ok"
                                    : item.status === "failed"
                                      ? "bg-error"
                                      : ["awaiting_approval", "recovery_required", "paused"].includes(item.status)
                                        ? "bg-warn"
                                        : "animate-pulse bg-accent",
                                )}
                                aria-hidden={true}
                              />
                              <span className="min-w-0 truncate font-medium">{item.title}</span>
                            </span>
                            <span className="shrink-0 rounded-full bg-surface-2 px-2 py-0.5 text-[10px] text-muted">
                              {t(`workflows.status.${item.status}`)}
                            </span>
                          </button>
                          <div className="flex items-center justify-between px-1.5 text-[10px] text-muted">
                            <span className="inline-flex items-center gap-1 font-mono">
                              <ShieldCheck size={10} className="text-accent" aria-hidden={true} />
                              {item.engine}
                            </span>
                            <span className="font-mono">
                              {doneNodes}/{item.nodes.length}
                            </span>
                          </div>
                        </div>
                      );
                    })}
                  </div>
                </section>

                <section className="space-y-2 rounded-card border border-border bg-surface p-4 shadow-xs">
                  <h2 className="flex items-center gap-1.5 text-sm font-medium text-text">
                    <FolderOpen size={14} className="text-accent" />
                    {t("workflows.projectTitle")}
                  </h2>
                  <p className="break-all rounded bg-surface-2/70 px-2.5 py-1.5 font-mono text-[11px] text-muted">
                    {workspace}
                  </p>
                  <p className="text-xs leading-relaxed text-muted">{t("workflows.projectHint")}</p>
                </section>
              </aside>
            </div>
          </div>
        )}
      </main>

      {installConfirmation && (
        <ConfirmDialog
          title={
            installConfirmation === "langgraph"
              ? t("workflows.engineSetup.langgraphConfirmTitle", { defaultValue: "Install the LangGraph workflow runtime?" })
              : t("workflows.engineSetup.confirmTitle")
          }
          body={
            installConfirmation === "langgraph"
              ? t("workflows.engineSetup.langgraphConfirmBody", {
                  revision: engine?.engines?.langgraph?.sourceRevision ?? engine?.sourceRevision ?? "",
                  defaultValue: "This creates an isolated Python 3.12 environment with the pinned MIT-licensed LangGraph scheduler and SQLite checkpointer (version {{revision}}). Dependency downloads require an internet connection.",
                })
              : t("workflows.engineSetup.confirmBody", { revision: engine?.engines?.evoflow?.sourceRevision ?? engine?.sourceRevision ?? "" })
          }
          confirmLabel={
            installConfirmation === "langgraph"
              ? t("workflows.engineSetup.langgraphConfirmInstall", { defaultValue: "Install LangGraph" })
              : t("workflows.engineSetup.confirmInstall")
          }
          tone={INSTALL_CONFIRM_TONE}
          onCancel={() => setInstallConfirmation(null)}
          onConfirm={() => {
            const target = installConfirmation;
            setInstallConfirmation(null);
            void act(async () => {
              setEngine(await client.installEngine(target));
            });
          }}
        />
      )}
      {acknowledging && (
        <ConfirmDialog
          title={t("workflows.acknowledgeTitle")}
          body={t("workflows.acknowledgeBody")}
          confirmLabel={t("workflows.acknowledge")}
          onCancel={() => setAcknowledging(null)}
          onConfirm={acknowledge}
        />
      )}
      {pendingRunInputsFor && (
        <RunInputsModal
          definition={pendingRunInputsFor}
          onCancel={() => setPendingRunInputsFor(null)}
          onSubmit={(inputs) => {
            const target = pendingRunInputsFor;
            setPendingRunInputsFor(null);
            void act(() => admit({ definition: target, requestId: crypto.randomUUID(), inputs }));
          }}
        />
      )}
    </div>
  );
}

function NodeEditor({
  node,
  nodes,
  definition,
  experts,
  models,
  capabilities,
  pinnedOutputs,
  savedWorkflows,
  onTogglePin,
  onTestNode,
  onChange,
  onRemove,
}: {
  node: WorkflowNode;
  nodes: WorkflowNode[];
  definition: WorkflowDefinition;
  experts: WorkflowExpert[];
  models: ReturnType<typeof flattenModelOptions>;
  capabilities: WorkflowCapabilities | null;
  pinnedOutputs: Record<string, Record<string, unknown>>;
  savedWorkflows: SavedWorkflow[];
  onTogglePin: (nodeId: string, output: Record<string, unknown> | null) => void;
  onTestNode: (nodeId: string, approved: boolean) => Promise<WorkflowNodeTestResult>;
  onChange: (node: WorkflowNode) => void;
  onRemove: () => void;
}) {
  const { t } = useTranslation("pages");
  const [copiedToken, setCopiedToken] = useState<string | null>(null);
  const lastInputRef = useRef<HTMLInputElement | HTMLTextAreaElement | null>(null);
  const expert = node.kind === "agent" ? experts.find((item) => item.id === node.expertId) : undefined;
  const ifElseDeps = nodes.filter((candidate) => candidate.kind === "if_else" && node.dependsOn.includes(candidate.id));
  const upstreamVars = collectNestedVarTokens(node.dependsOn, pinnedOutputs, definition.inputsSchema, node.kind === "loop");
  const visual = getWorkflowNodeVisual(node, 14);

  const insertOrCopyToken = (token: string) => {
    void navigator.clipboard?.writeText(token).catch(() => {});
    const target = lastInputRef.current;
    if (target && document.contains(target)) {
      const start = target.selectionStart ?? target.value.length;
      const end = target.selectionEnd ?? target.value.length;
      const next = `${target.value.slice(0, start)}${token}${target.value.slice(end)}`;
      const setter = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(target), "value")?.set;
      setter?.call(target, next);
      target.dispatchEvent(new Event("input", { bubbles: true }));
      target.focus();
      const cursor = start + token.length;
      try {
        target.setSelectionRange(cursor, cursor);
      } catch {
        /* non-selectable input */
      }
    }
    setCopiedToken(token);
    setTimeout(() => setCopiedToken((current) => (current === token ? null : current)), 1400);
  };

  return (
    <article
      id={`workflow-node-editor-${node.id}`}
      className="min-w-0 space-y-3 rounded-2xl border border-border bg-surface p-3.5 shadow-xs"
      onFocusCapture={(event: FocusEvent<HTMLElement>) => {
        const target = event.target;
        if (
          (target instanceof HTMLInputElement && target.type !== "checkbox" && target.type !== "number")
          || target instanceof HTMLTextAreaElement
        ) {
          lastInputRef.current = target;
        }
      }}
    >
      {/* Colored Node Header Banner */}
      <div className="flex items-center gap-2.5 border-b border-border-faint pb-2.5">
        <span style={visual.iconBoxStyle} className="flex h-7 w-7 shrink-0 items-center justify-center rounded-xl">
          {visual.icon}
        </span>
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-1.5">
            <span className="truncate font-mono text-xs font-semibold text-text">{node.id}</span>
            <span
              style={visual.badgeStyle}
              className="shrink-0 rounded-md border px-1.5 py-0.5 text-[9px] font-semibold uppercase tracking-wider"
            >
              {visual.badgeText}
            </span>
          </div>
        </div>
        <button
          type="button"
          className="rounded-lg p-1.5 text-muted transition-colors hover:bg-error/10 hover:text-error"
          aria-label={t("workflows.removeNode")}
          onClick={onRemove}
        >
          <Trash2 size={14} />
        </button>
      </div>

      {upstreamVars.length > 0 && (
        <div className="space-y-1.5 rounded-xl border border-border-faint bg-surface-2/50 p-2.5">
          <span className="block text-[10px] font-semibold uppercase tracking-wider text-muted">
            {t("workflows.studio.insertOrCopyVar", { defaultValue: "Variables (click to insert or copy)" })}
          </span>
          <div className="flex flex-wrap gap-1.5">
            {upstreamVars.map((token) => (
              <button
                key={token}
                type="button"
                onClick={() => insertOrCopyToken(token)}
                title={t("workflows.studio.copyVar", { defaultValue: "Copy variable reference" })}
                className="inline-flex items-center gap-1 rounded-md border border-border bg-surface px-1.5 py-0.5 font-mono text-[10px] text-text transition-colors hover:border-accent/50 hover:text-accent"
              >
                {copiedToken === token ? <Check size={10} className="text-ok" /> : <Copy size={9} className="text-muted" />}
                <span>{token}</span>
              </button>
            ))}
          </div>
        </div>
      )}

      {node.kind === "agent" ? <>
        <Field label={t("workflows.expert")}><select className={inputClass} value={node.expertId} onChange={(event) => onChange({ ...node, expertId: event.target.value })}><option value="">{t("workflows.selectExpert")}</option>{node.expertId && !experts.some((item) => item.id === node.expertId) && <option value={node.expertId} disabled>{t("workflows.templates.unavailableExpert", { expert: node.expertId })}</option>}{experts.map((expert) => <option key={expert.id} value={expert.id}>{expert.id}</option>)}</select></Field>
        {expert?.description && <p className="break-words text-xs text-muted">{expert.description}</p>}
        <Field label={t("workflows.nodeGoal")}><textarea className={inputClass} rows={2} value={node.goal} onChange={(event) => onChange({ ...node, goal: event.target.value })} /></Field>
        <Field label={t("workflows.viewpoint")}><input className={inputClass} value={node.viewpoint ?? ""} onChange={(event) => onChange({ ...node, viewpoint: event.target.value || null })} /></Field>
        <Field label={t("workflows.model")}><select className={inputClass} value={node.model.kind === "pinned" ? node.model.modelId : ""} onChange={(event) => onChange({ ...node, model: event.target.value ? { kind: "pinned", modelId: event.target.value, variant: null } : { kind: "inherit-expert" } })}><option value="">{t("workflows.inheritModel")}</option>{node.model.kind === "pinned" && !models.some((item) => item.key === (node.model.kind === "pinned" ? node.model.modelId : "")) && <option value={node.model.modelId} disabled>{t("workflows.unavailableModel", { model: node.model.modelId })}</option>}{models.map((model) => <option key={model.key} value={model.key}>{model.providerName} / {model.modelName}</option>)}</select></Field>
        {node.model.kind === "inherit-expert" && <p className="break-all text-xs text-muted">{expert?.model ? t("workflows.inheritedExpertModel", { model: expert.model }) : t("workflows.inheritedWorkspaceDefault")}</p>}
        {node.model.kind === "pinned" && <Field label={t("workflows.variant")}><input className={inputClass} value={node.model.variant ?? ""} onChange={(event) => { if (node.model.kind === "pinned") onChange({ ...node, model: { ...node.model, variant: event.target.value || null } }); }} /></Field>}
        <CapabilitySelectHelpers node={node} capabilities={capabilities} onChange={onChange} />
        <fieldset className="space-y-2 border-t border-border-faint pt-2"><legend className="mb-1 text-xs font-medium text-text">{t("workflows.inputs")}</legend>{node.inputs.map((input, index) => <div key={index} className="grid gap-2 rounded-xl border border-border bg-surface-2/35 p-2 sm:grid-cols-[minmax(0,1fr)_minmax(0,1fr)_auto]"><Field label={t("workflows.artifactPath")}><input className={cn(inputClass, "font-mono text-xs")} value={input.path} onChange={(event) => onChange({ ...node, inputs: node.inputs.map((item, itemIndex) => itemIndex === index ? { ...item, path: event.target.value } : item) })} /></Field><Field label={t("workflows.artifactDescription")}><input className={inputClass} value={input.description} onChange={(event) => onChange({ ...node, inputs: node.inputs.map((item, itemIndex) => itemIndex === index ? { ...item, description: event.target.value } : item) })} /></Field><button className={buttonClass} aria-label={t("workflows.removeArtifact")} onClick={() => onChange({ ...node, inputs: node.inputs.filter((_, itemIndex) => itemIndex !== index) })}><Trash2 size={13} /></button></div>)}<button className={cn(buttonClass, "text-xs py-1")} onClick={() => onChange({ ...node, inputs: [...node.inputs, { path: "", description: "" }] })}>{t("workflows.addInput")}</button></fieldset>
        <fieldset className="space-y-2 border-t border-border-faint pt-2"><legend className="mb-1 text-xs font-medium text-text">{t("workflows.outputs")}</legend>{node.outputContract.artifacts.map((path, index) => <div key={index} className="flex min-w-0 gap-2"><input aria-label={t("workflows.outputPath", { index: index + 1 })} className={cn(inputClass, "font-mono text-xs")} value={path} onChange={(event) => onChange({ ...node, outputContract: { ...node.outputContract, artifacts: node.outputContract.artifacts.map((item, itemIndex) => itemIndex === index ? event.target.value : item) } })} /><button className={buttonClass} aria-label={t("workflows.removeArtifact")} onClick={() => onChange({ ...node, outputContract: { ...node.outputContract, artifacts: node.outputContract.artifacts.filter((_, itemIndex) => itemIndex !== index) } })}><Trash2 size={13} /></button></div>)}<button className={cn(buttonClass, "text-xs py-1")} onClick={() => onChange({ ...node, outputContract: { ...node.outputContract, artifacts: [...node.outputContract.artifacts, ""] } })}>{t("workflows.addOutput")}</button></fieldset>
        <label className="flex items-center gap-2 text-xs text-text"><input type="checkbox" checked={node.outputContract.requireEvidence} onChange={(event) => onChange({ ...node, outputContract: { ...node.outputContract, requireEvidence: event.target.checked } })} />{t("workflows.requireEvidence")}</label>
      </> : node.kind === "llm" ? <>
        <div className="grid grid-cols-[minmax(0,1fr)_96px] gap-2">
          <Field label={t("workflows.model")}><select className={inputClass} value={node.model.kind === "pinned" ? node.model.modelId : ""} onChange={(event) => onChange({ ...node, model: event.target.value ? { kind: "pinned", modelId: event.target.value, variant: null } : { kind: "inherit-expert" } })}><option value="">{t("workflows.inheritModel")}</option>{models.map((model) => <option key={model.key} value={model.key}>{model.providerName} / {model.modelName}</option>)}</select></Field>
          <Field label={t("workflows.studio.llmTemp", { defaultValue: "Temp" })}><input type="number" step={0.1} min={0} max={2} className={inputClass} value={node.temperature ?? 0.2} onChange={(event) => onChange({ ...node, temperature: Number(event.target.value) })} /></Field>
        </div>
        <Field label={t("workflows.v2.systemPrompt", { defaultValue: "System prompt (optional)" })}><textarea className={inputClass} rows={2} value={node.systemPrompt ?? ""} onChange={(event) => onChange({ ...node, systemPrompt: event.target.value || null })} /></Field>
        <Field label={t("workflows.v2.userPrompt", { defaultValue: "User prompt" })}><textarea className={inputClass} rows={3} value={node.userPrompt} onChange={(event) => onChange({ ...node, userPrompt: event.target.value })} /></Field>
        <Field label={t("workflows.studio.llmSchema", { defaultValue: "Response JSON schema (optional)" })}>
          <textarea
            key={`${node.id}:llm-schema`}
            className={cn(inputClass, "bg-surface-2/40 font-mono text-xs")}
            rows={2}
            defaultValue={node.responseSchema ? JSON.stringify(node.responseSchema, null, 2) : ""}
            onBlur={(event) => {
              const raw = event.target.value.trim();
              if (!raw) {
                onChange({ ...node, responseSchema: null });
                return;
              }
              try {
                const parsed = JSON.parse(raw);
                if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
                  onChange({ ...node, responseSchema: parsed as Record<string, unknown> });
                }
              } catch {
                /* keep typing */
              }
            }}
          />
        </Field>
      </> : node.kind === "code" ? <>
        <div className="grid grid-cols-[minmax(0,1fr)_96px] gap-2">
          <Field label={t("workflows.v2.language", { defaultValue: "Language" })}><select className={inputClass} value={node.language} onChange={(event) => onChange({ ...node, language: event.target.value as "python" | "r" | "shell" })}>{CODE_LANG_OPTIONS.map((opt) => <option key={opt.value} value={opt.value}>{t(opt.labelKey, { defaultValue: opt.defaultLabel })}</option>)}</select></Field>
          <Field label={t("workflows.studio.httpTimeout", { defaultValue: "Timeout (s)" })}><input type="number" min={5} max={600} className={inputClass} value={node.timeoutSec ?? 60} onChange={(event) => onChange({ ...node, timeoutSec: Number(event.target.value) || null })} /></Field>
        </div>
        <Field label={t("workflows.v2.scriptPath", { defaultValue: "Workspace script path (optional)" })}><input className={cn(inputClass, "font-mono text-xs")} value={node.scriptPath ?? ""} onChange={(event) => onChange({ ...node, scriptPath: event.target.value || null })} /></Field>
        <Field label={t("workflows.v2.inlineScript", { defaultValue: "Inline script" })}><textarea className={cn(inputClass, "bg-surface-2/40 font-mono text-xs")} rows={5} value={node.script ?? ""} onChange={(event) => onChange({ ...node, script: event.target.value || null })} /></Field>
        <Field label={t("workflows.studio.codeArgs", { defaultValue: "CLI arguments (one per line)" })}><textarea className={cn(inputClass, "font-mono text-xs")} rows={2} value={(node.args ?? []).join("\n")} onChange={(event) => onChange({ ...node, args: event.target.value.split("\n").filter((line) => line.length > 0) })} /></Field>
      </> : node.kind === "tool" ? <>
        <CapabilitySelectHelpers node={node} capabilities={capabilities} onChange={onChange} />
        <Field label={t("workflows.v2.serverId", { defaultValue: "Server ID" })}><input className={cn(inputClass, "font-mono text-xs")} value={node.serverId} onChange={(event) => onChange({ ...node, serverId: event.target.value })} /></Field>
        <Field label={t("workflows.v2.toolName", { defaultValue: "Tool name" })}><input className={cn(inputClass, "font-mono text-xs")} value={node.toolName} onChange={(event) => onChange({ ...node, toolName: event.target.value })} /></Field>
        <Field label={t("workflows.v2.argumentsJson", { defaultValue: "Arguments (JSON)" })}><textarea key={`${node.id}:tool-args`} className={cn(inputClass, "bg-surface-2/40 font-mono text-xs")} rows={3} defaultValue={JSON.stringify(node.arguments ?? {}, null, 2)} onBlur={(event) => { try { const parsed = JSON.parse(event.target.value || "{}"); if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) onChange({ ...node, arguments: parsed }); } catch { /* keep typing */ } }} /></Field>
      </> : node.kind === "http" ? <>
        <div className="grid grid-cols-[96px_minmax(0,1fr)_82px] gap-2">
          <Field label={t("workflows.v2.httpMethod", { defaultValue: "Method" })}><select className={inputClass} value={node.method} onChange={(event) => onChange({ ...node, method: event.target.value as "GET" | "POST" | "PUT" | "PATCH" | "DELETE" })}>{HTTP_METHOD_OPTIONS.map((m) => <option key={m} value={m}>{m}</option>)}</select></Field>
          <Field label={t("workflows.v2.httpUrl", { defaultValue: "URL" })}><input className={cn(inputClass, "font-mono text-xs")} value={node.url} onChange={(event) => onChange({ ...node, url: event.target.value })} /></Field>
          <Field label={t("workflows.studio.httpTimeout", { defaultValue: "Timeout (s)" })}><input type="number" min={5} max={300} className={inputClass} value={node.timeoutSec ?? 30} onChange={(event) => onChange({ ...node, timeoutSec: Number(event.target.value) || null })} /></Field>
        </div>
        <KeyValueMapEditor
          title={t("workflows.studio.httpHeaders", { defaultValue: "Headers" })}
          entries={node.headers ?? {}}
          onChange={(headers) => onChange({ ...node, headers })}
          keyPlaceholder={t("workflows.studio.headerKeyPlaceholder", { defaultValue: "Header" })}
          valuePlaceholder={t("workflows.studio.headerValPlaceholder", { defaultValue: "Value" })}
        />
        <KeyValueMapEditor
          title={t("workflows.studio.httpQuery", { defaultValue: "Query parameters" })}
          entries={node.query ?? {}}
          onChange={(query) => onChange({ ...node, query })}
          keyPlaceholder={t("workflows.studio.queryKeyPlaceholder", { defaultValue: "Param" })}
          valuePlaceholder={t("workflows.studio.queryValPlaceholder", { defaultValue: "Value" })}
        />
        <Field label={t("workflows.studio.httpBody", { defaultValue: "Request body (JSON or text)" })}>
          <textarea
            key={`${node.id}:http-body`}
            className={cn(inputClass, "bg-surface-2/40 font-mono text-xs")}
            rows={2}
            defaultValue={node.body === undefined || node.body === null ? "" : typeof node.body === "string" ? node.body : JSON.stringify(node.body, null, 2)}
            onBlur={(event) => {
              const raw = event.target.value.trim();
              if (!raw) {
                onChange({ ...node, body: null });
                return;
              }
              try {
                onChange({ ...node, body: JSON.parse(raw) });
              } catch {
                onChange({ ...node, body: event.target.value });
              }
            }}
          />
        </Field>
        <Field label={t("workflows.v2.extractJsonPath", { defaultValue: "Extract JSON path (optional)" })}><input className={cn(inputClass, "font-mono text-xs")} value={node.extractJsonPath ?? ""} onChange={(event) => onChange({ ...node, extractJsonPath: event.target.value || null })} /></Field>
      </> : node.kind === "template" ? <>
        <Field label={t("workflows.v2.templateKind", { defaultValue: "Template kind" })}><select className={inputClass} value={node.template} onChange={(event) => onChange({ ...node, template: event.target.value as "join" | "jinja" | "json_extract" })}><option value="join">{t("workflows.dag.join")}</option><option value="jinja">{t("workflows.v2.jinjaOption", { defaultValue: "Jinja template" })}</option><option value="json_extract">{t("workflows.v2.jsonExtractOption", { defaultValue: "JSON extract" })}</option></select></Field>
        {node.template === "join" ? (
          <>
            <Field label={t("workflows.v2.joinMode", { defaultValue: "Join mode" })}><select className={inputClass} value={node.joinMode ?? "all"} onChange={(event) => onChange({ ...node, joinMode: event.target.value as "all" | "any_settled" })}><option value="all">{t("workflows.v2.joinAll", { defaultValue: "Wait for all branches" })}</option><option value="any_settled">{t("workflows.v2.joinAnySettled", { defaultValue: "Any settled branch" })}</option></select></Field>
            <p className="text-xs text-muted">{t("workflows.joinHint")}</p>
          </>
        ) : (
          <Field label={t("workflows.v2.templateSource", { defaultValue: "Source template / path" })}><textarea className={cn(inputClass, "bg-surface-2/40 font-mono text-xs")} rows={4} value={node.source ?? ""} onChange={(event) => onChange({ ...node, source: event.target.value })} /></Field>
        )}
      </> : node.kind === "if_else" ? <>
        <div className="space-y-2">
          <p className="text-xs font-medium text-text">{t("workflows.v2.conditionalBranches", { defaultValue: "Conditional branches" })}</p>
          {node.branches.map((branch, idx) => (
            <div key={idx} className="space-y-1.5 rounded-xl border border-border bg-surface-2/35 p-2.5">
              <div className="flex gap-1.5">
                <input className={cn(inputClass, "font-mono text-xs")} placeholder={t("workflows.v2.branchIdPlaceholder", { defaultValue: "branch id" })} value={branch.id} onChange={(e) => onChange({ ...node, branches: node.branches.map((b, i) => i === idx ? { ...b, id: e.target.value } : b) })} />
                <input className={cn(inputClass, "text-xs")} placeholder={t("workflows.v2.branchLabelPlaceholder", { defaultValue: "label" })} value={branch.label} onChange={(e) => onChange({ ...node, branches: node.branches.map((b, i) => i === idx ? { ...b, label: e.target.value } : b) })} />
                <button type="button" className={cn(buttonClass, "px-2")} onClick={() => onChange({ ...node, branches: node.branches.filter((_, i) => i !== idx) })}><Trash2 size={12} /></button>
              </div>
              <input className={cn(inputClass, "font-mono text-xs")} placeholder={t("workflows.v2.branchConditionPlaceholder", { defaultValue: "nodes.prev.outputs.ok == true" })} value={branch.condition} onChange={(e) => onChange({ ...node, branches: node.branches.map((b, i) => i === idx ? { ...b, condition: e.target.value } : b) })} />
            </div>
          ))}
          <button type="button" className={cn(buttonClass, "text-xs py-1")} onClick={() => onChange({ ...node, branches: [...node.branches, { id: `branch_${node.branches.length + 1}`, label: `Branch ${node.branches.length + 1}`, condition: "true" }] })}>{t("workflows.v2.addBranch", { defaultValue: "Add branch" })}</button>
        </div>
        <Field label={t("workflows.v2.defaultBranchId", { defaultValue: "Default branch ID" })}><input className={cn(inputClass, "font-mono text-xs")} value={node.defaultBranchId} onChange={(e) => onChange({ ...node, defaultBranchId: e.target.value })} /></Field>
      </> : node.kind === "loop" ? <>
        <Field label={t("workflows.v2.loopMode", { defaultValue: "Loop mode" })}><select className={inputClass} value={node.mode} onChange={(e) => onChange({ ...node, mode: e.target.value as "for_each" | "while" })}><option value="for_each">{t("workflows.v2.loopForEach", { defaultValue: "For each" })}</option><option value="while">{t("workflows.v2.loopWhile", { defaultValue: "While" })}</option></select></Field>
        {node.mode === "for_each"
          ? <Field label={t("workflows.v2.itemsExpr", { defaultValue: "Items expression" })}><input className={cn(inputClass, "font-mono text-xs")} value={node.itemsExpr ?? ""} onChange={(e) => onChange({ ...node, itemsExpr: e.target.value })} /></Field>
          : <Field label={t("workflows.v2.conditionExpr", { defaultValue: "Condition expression" })}><input className={cn(inputClass, "font-mono text-xs")} value={node.conditionExpr ?? ""} onChange={(e) => onChange({ ...node, conditionExpr: e.target.value })} /></Field>}
        <Field label={t("workflows.v2.maxIterations", { defaultValue: "Max iterations (1-20)" })}><input type="number" min={1} max={20} className={inputClass} value={node.maxIterations} onChange={(e) => onChange({ ...node, maxIterations: Math.min(20, Math.max(1, Number(e.target.value) || 1)) })} /></Field>
        <LoopBodyEditor bodyNodes={node.bodyNodes} onChange={(bodyNodes) => onChange({ ...node, bodyNodes })} />
      </> : node.kind === "human_gate" ? <>
        <Field label={t("workflows.v2.approvalPrompt", { defaultValue: "Approval prompt" })}><textarea className={inputClass} rows={3} value={node.prompt} onChange={(e) => onChange({ ...node, prompt: e.target.value })} /></Field>
        <Field label={t("workflows.studio.humanReviewArtifacts", { defaultValue: "Review artifacts (one path per line)" })}>
          <textarea
            className={cn(inputClass, "font-mono text-xs")}
            rows={2}
            value={(node.reviewArtifacts ?? []).join("\n")}
            onChange={(e) => onChange({ ...node, reviewArtifacts: e.target.value.split("\n").map((s) => s.trim()).filter(Boolean) })}
          />
        </Field>
        <InputSchemaEditor
          compact={true}
          title={t("workflows.studio.humanFormFields", { defaultValue: "Review form fields" })}
          fields={node.formFields ?? []}
          onChange={(formFields) => onChange({ ...node, formFields })}
        />
      </> : <>
        <Field label={t("workflows.v2.subflowScope", { defaultValue: "Scope" })}><select className={inputClass} value={node.scope} onChange={(e) => onChange({ ...node, scope: e.target.value as "project" | "builtin" })}><option value="project">{t("workflows.v2.scopeProject", { defaultValue: "Project" })}</option><option value="builtin">{t("workflows.v2.scopeBuiltin", { defaultValue: "Built-in" })}</option></select></Field>
        <Field label={t("workflows.v2.targetWorkflow", { defaultValue: "Target workflow" })}><select className={inputClass} value={node.workflowId} onChange={(e) => onChange({ ...node, workflowId: e.target.value })}><option value="">{t("workflows.v2.selectWorkflow", { defaultValue: "Select workflow…" })}</option>{savedWorkflows.filter((w) => w.scope === node.scope).map((w) => <option key={w.id} value={w.id}>{w.definition.title} ({w.id})</option>)}</select></Field>
        <KeyValueMapEditor
          title={t("workflows.studio.subflowInputMapping", { defaultValue: "Input mapping" })}
          entries={node.inputMapping ?? {}}
          onChange={(inputMapping) => onChange({ ...node, inputMapping })}
          keyPlaceholder={t("workflows.studio.subflowKeyPlaceholder", { defaultValue: "Input key" })}
          valuePlaceholder={t("workflows.studio.subflowExprPlaceholder", { defaultValue: "{{#nodes.prev.outputs#}}" })}
        />
      </>}

      {node.kind !== "if_else" && node.kind !== "human_gate" && (
        <ReliabilitySection
          onError={node.onError}
          retryPolicy={node.retryPolicy}
          onChange={(onError, retryPolicy) => onChange({ ...node, onError, retryPolicy })}
        />
      )}

      <NodeTestPanel
        node={node}
        definition={definition}
        pinnedOutputs={pinnedOutputs}
        onTestNode={onTestNode}
        onTogglePin={onTogglePin}
      />

      {ifElseDeps.length > 0 && (
        <Field label={t("workflows.v2.branchConditionWhen", { defaultValue: "Branch condition (when)" })}>
          <select
            className={cn(inputClass, "font-mono text-xs")}
            value={node.when ? `${node.when.sourceNode}:${node.when.branchId}` : ""}
            onChange={(e) => {
              if (!e.target.value) {
                onChange({ ...node, when: null });
                return;
              }
              const [sourceNode, branchId] = e.target.value.split(":");
              if (sourceNode && branchId) onChange({ ...node, when: { sourceNode, branchId } });
            }}
          >
            <option value="">{t("workflows.v2.alwaysAfterDep", { defaultValue: "Always run after dependency" })}</option>
            {ifElseDeps.flatMap((src) =>
              src.kind === "if_else"
                ? [...src.branches.map((b) => ({ id: b.id, label: b.label })), { id: src.defaultBranchId, label: t("workflows.v2.elseBranch", { defaultValue: "Else" }) }].map((b) => (
                    <option key={`${src.id}:${b.id}`} value={`${src.id}:${b.id}`}>
                      {src.id} → {b.label} ({b.id})
                    </option>
                  ))
                : [],
            )}
          </select>
        </Field>
      )}

      <fieldset className="space-y-2 border-t border-border-faint pt-2.5">
        <legend className="mb-1 text-[11px] font-semibold uppercase tracking-wider text-muted">{t("workflows.dependencies")}</legend>
        <div className="flex flex-wrap gap-1.5">
          {nodes.filter((candidate) => candidate.id !== node.id).map((candidate) => {
            const active = node.dependsOn.includes(candidate.id);
            return (
              <label
                key={candidate.id}
                className={cn(
                  "inline-flex cursor-pointer items-center gap-1.5 rounded-full border px-2.5 py-1 font-mono text-[11px] transition-colors",
                  active ? "border-accent/50 bg-accent/10 text-accent" : "border-border bg-surface-2/40 text-muted hover:text-text",
                )}
              >
                <input
                  type="checkbox"
                  className="sr-only"
                  checked={active}
                  onChange={(event) =>
                    onChange({
                      ...node,
                      dependsOn: event.target.checked
                        ? [...node.dependsOn, candidate.id]
                        : node.dependsOn.filter((id) => id !== candidate.id),
                    })
                  }
                />
                <span>{candidate.id}</span>
              </label>
            );
          })}
        </div>
        {nodes.length < 2 && <p className="text-xs text-muted">{t("workflows.noDependencies")}</p>}
      </fieldset>
    </article>
  );
}

function NodeReceipt({ execution, busy, paused, canRetry, onRetry, onAcknowledge, onReply, onReplyHost }: {
  execution: WorkflowNodeExecution;
  busy: boolean;
  paused: boolean;
  canRetry: boolean;
  onRetry: () => void;
  onAcknowledge: () => void;
  onReply: (requestId: string, sessionId: string, reply: "once" | "reject") => void;
  onReplyHost: (requestId: string, approved: boolean, payload?: Record<string, unknown> | null, leaseScope?: "once" | "run") => void;
}) {
  const { t } = useTranslation("pages");
  const lastAttempt = execution.attempts[execution.attempts.length - 1];
  const pending = lastAttempt?.pendingApproval;
  const [gateForm, setGateForm] = useState<Record<string, string>>({});
  const visual = getWorkflowNodeVisual(execution.node, 14);
  return (
    <article id={`workflow-node-run-${execution.node.id}`} className="min-w-0 space-y-3 rounded-2xl border border-border bg-surface p-4 shadow-2xs">
      <div className="flex flex-wrap items-start justify-between gap-2">
        <div className="flex min-w-0 items-center gap-2.5">
          <span style={visual.iconBoxStyle} className="flex h-7 w-7 shrink-0 items-center justify-center rounded-xl">
            {visual.icon}
          </span>
          <div className="min-w-0">
            <h3 className="break-all font-mono text-sm font-medium text-text">{execution.node.id}</h3>
            <span
              style={visual.badgeStyle}
              className="inline-block rounded border px-1.5 py-0.2 text-[9px] font-semibold uppercase tracking-wider"
            >
              {visual.badgeText}
            </span>
          </div>
        </div>
        <span className={cn(
          "inline-flex items-center gap-1 rounded-full px-2.5 py-0.5 text-[11px] font-medium",
          execution.status === "complete"
            ? "bg-ok/10 text-ok"
            : ["failed", "blocked"].includes(execution.status)
              ? "bg-error/10 text-error"
              : ["awaiting_approval", "recovery_required"].includes(execution.status)
                ? "bg-warn/10 text-warn"
                : "bg-surface-2 text-muted",
        )}>
          {execution.status === "complete" && <CheckCircle2 size={11} aria-hidden={true} />}
          {t(`workflows.status.${execution.status}`, { defaultValue: execution.status })}
        </span>
      </div>
      <p className="break-words text-xs text-muted">{describeWorkflowNodeSummary(execution.node, t("workflows.joinHint"))}</p>
      {execution.node.kind === "agent" && execution.node.viewpoint && <p className="whitespace-pre-wrap break-words text-xs text-muted">{t("workflows.viewpointAssignment", { viewpoint: execution.node.viewpoint })}</p>}
      {execution.binding && <><dl className="grid gap-1 text-xs text-muted"><div><dt className="inline font-medium text-text">{t("workflows.expert")}{": "}</dt><dd className="inline break-all">{execution.binding.expertId}</dd></div><div><dt className="inline font-medium text-text">{t("workflows.frozenModel")}{": "}</dt><dd className="inline break-all">{execution.binding.modelId}{execution.binding.variant && ` / ${execution.binding.variant}`}</dd></div><div><dt className="inline font-medium text-text">{t("workflows.binding")}{": "}</dt><dd className="inline break-all font-mono">{execution.binding.configurationFingerprint}</dd></div></dl><p className="text-xs text-muted">{t("workflows.boundModelHint")}</p></>}
      {execution.error && <p className="break-words text-xs text-error">{execution.error === "Quota or rate limit reached. Check provider usage and retry later."
        ? t("workflows.modelQuota") : execution.error}</p>}
      {execution.node.kind === "tool" && execution.node.serverId === "matscope" &&
        execution.node.toolName === "thermal_research_data" &&
        <ThermalSourceSummary outputs={lastAttempt?.outputs} />}
      {pending && lastAttempt.sessionId && <div className="space-y-2 rounded-input border border-accent/30 p-3">
        <p className="text-sm font-medium text-text">{t("workflows.approval")}</p><p className="break-all font-mono text-xs text-muted">{pending.action}</p><ul className="space-y-1">{pending.resources.map((resource, index) => <li key={`${index}:${resource}`} className="break-all font-mono text-xs text-muted">{resource}</li>)}</ul>
        <div className="flex flex-wrap gap-2"><button className={buttonClass} disabled={busy} onClick={() => onReply(pending.requestId, lastAttempt.sessionId ?? "", "once")}>{t("workflows.allowOnce")}</button><button className={buttonClass} disabled={busy} onClick={() => onReply(pending.requestId, lastAttempt.sessionId ?? "", "reject")}>{t("workflows.reject")}</button></div>
      </div>}
      {pending && !lastAttempt.sessionId && <div className="space-y-2 rounded-input border border-warn/40 bg-warn/5 p-3">
        <p className="text-sm font-medium text-text">{t("workflows.approval")}</p>
        {pending.prompt && <p className="whitespace-pre-wrap break-words text-xs text-text">{pending.prompt}</p>}
        <p className="break-all font-mono text-xs text-muted">{pending.action}</p>
        <ul className="space-y-1">{pending.resources.map((resource, index) => <li key={`${index}:${resource}`} className="break-all font-mono text-xs text-muted">{resource}</li>)}</ul>
        {pending.formFields && pending.formFields.length > 0 && (
          <div className="space-y-2 pt-1">
            {pending.formFields.map((field) => (
              <Field key={field.key} label={`${field.label}${field.required ? " *" : ""}`}>
                <input
                  className={cn(inputClass, "py-1.5 text-xs")}
                  value={gateForm[field.key] ?? ""}
                  onChange={(e) => setGateForm((prev) => ({ ...prev, [field.key]: e.target.value }))}
                />
              </Field>
            ))}
          </div>
        )}
        <div className="flex flex-wrap gap-2">
          <button className={buttonClass} disabled={busy} onClick={() => onReplyHost(pending.requestId, true, pending.kind === "human_gate" ? gateForm : null)}>{t("workflows.allowOnce")}</button>
          {pending.kind !== "human_gate" && (
            <button className={cn(buttonClass, "border-accent/40 text-accent")} disabled={busy} onClick={() => onReplyHost(pending.requestId, true, null, "run")}>
              {t("workflows.studio.allowForRun", { defaultValue: "Allow for this run" })}
            </button>
          )}
          <button className={buttonClass} disabled={busy} onClick={() => onReplyHost(pending.requestId, false, null)}>{t("workflows.reject")}</button>
        </div>
      </div>}
      <div className="flex flex-wrap items-center gap-3">
        {["failed", "blocked", "interrupted"].includes(execution.status) && <button className={buttonClass} disabled={busy || !canRetry} onClick={onRetry}>{t("workflows.retry")}</button>}
        {execution.status === "recovery_required" && <button className={buttonClass} disabled={busy} onClick={onAcknowledge}>{t("workflows.acknowledge")}</button>}
        {lastAttempt?.sessionId && <Link className="text-xs text-link hover:underline" to={`/live/${encodeURIComponent(lastAttempt.sessionId)}`}>{t("workflows.openSession")}</Link>}
      </div>
      {paused && ["failed", "blocked", "interrupted", "queued"].includes(execution.status) && <p className="text-xs text-muted">{t("workflows.retryPausedHint")}</p>}
      {execution.attempts.map((attempt) => <details key={attempt.id} className="min-w-0 text-xs">
        <summary className="cursor-pointer text-muted">{t("workflows.attempt", { index: attempt.index })}{" · "}{t(`workflows.status.${attempt.status}`, { defaultValue: attempt.status })}{attempt.selectedBranch ? ` (${attempt.selectedBranch})` : ""}</summary>
        <div className="mt-2 space-y-2 border-l border-border pl-3">
          <p className="break-all font-mono text-muted">{attempt.id}</p>
          {attempt.handoff && <><p className="whitespace-pre-wrap break-words text-text">{attempt.handoff.summary}</p>{attempt.handoff.limitations.map((limitation, index) => <p key={index} className="break-words text-muted">{limitation}</p>)}<ul>{attempt.handoff.evidence.map((evidence, index) => <li key={index} className="break-words text-muted">{evidence.description}{" · "}<span className="font-mono">{evidence.kind === "source" ? evidence.url : evidence.path}</span></li>)}</ul></>}
          {attempt.outputs && <pre className="max-h-40 overflow-auto rounded bg-surface-2/60 p-2 font-mono text-[10px] text-text">{JSON.stringify(attempt.outputs, null, 2)}</pre>}
          {[...attempt.inputReceipts, ...attempt.artifacts].map((artifact, index) => <div key={`${index}:${artifact.path}`} className="break-all font-mono text-muted"><p className="text-text">{artifact.path}</p><p>{artifact.sha256}</p></div>)}
          {attempt.error && <p className="break-words text-error">{attempt.error}</p>}
        </div>
      </details>)}
    </article>
  );
}

function Field({ label, children }: { label: string; children: ReactElement<{ id?: string }> }) {
  const id = useId();
  return <div className="min-w-0 space-y-1.5"><label htmlFor={id} className="block text-xs font-medium text-text">{label}</label>{cloneElement(children, { id })}</div>;
}
