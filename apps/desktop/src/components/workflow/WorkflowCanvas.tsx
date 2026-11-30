import { useCallback, useEffect, useMemo, useRef, useState, type DragEvent } from "react";
import { useTranslation } from "react-i18next";
import {
  ArrowDownUp,
  ArrowLeftRight,
  Eye,
  FileCheck2,
  LayoutGrid,
  Maximize2,
  Minus,
  MousePointerClick,
  Pin,
  Plus,
  Trash2,
  X,
} from "lucide-react";
import {
  Background,
  BackgroundVariant,
  BaseEdge,
  EdgeLabelRenderer,
  Handle,
  MarkerType,
  MiniMap,
  Panel,
  Position,
  ReactFlow,
  ReactFlowProvider,
  applyEdgeChanges,
  applyNodeChanges,
  getBezierPath,
  useReactFlow,
  useViewport,
  type Connection,
  type Edge,
  type EdgeProps,
  type Node,
  type NodeProps,
  type XYPosition,
} from "@xyflow/react";
import type { WorkflowDefinition, WorkflowNode, WorkflowNodeExecution, WorkflowNodeStatus } from "@ai4s/sdk";
import { layoutDag } from "./dagLayout";
import { describeWorkflowNodeSummary, describeWorkflowNodeTitle } from "./DagPreview";
import { getHttpMethodStyle, getWorkflowNodeVisual } from "./nodeVisuals";
import "@xyflow/react/dist/style.css";
import "./workflowCanvas.css";

export const WORKFLOW_PALETTE_TYPE = "application/x-matscope-workflow";
export type WorkflowPaletteNodeKind =
  | "agent"
  | "llm"
  | "code"
  | "tool"
  | "http"
  | "join"
  | "jinja"
  | "json_extract"
  | "if_else"
  | "loop"
  | "human_gate"
  | "subworkflow";
export type WorkflowPaletteItem = { kind: WorkflowPaletteNodeKind } | { kind: "module"; id: string };
export type CanvasOrientation = "LR" | "TB";

let currentDraggedPaletteItem: WorkflowPaletteItem | null = null;
export function setActivePaletteDragItem(item: WorkflowPaletteItem | null) {
  currentDraggedPaletteItem = item;
}
export function getActivePaletteDragItem(): WorkflowPaletteItem | null {
  return currentDraggedPaletteItem;
}

type CanvasNode = Node<{
  definition: WorkflowNode;
  label: string;
  orientation: CanvasOrientation;
  disabled: boolean;
  executionStatus?: WorkflowNodeStatus;
  pinned?: boolean;
}, "workflow">;

function statusCardRing(status?: WorkflowNodeStatus): string {
  if (!status) return "";
  if (status === "complete") return "border-ok/65 ring-2 ring-ok/20";
  if (status === "running" || status === "preparing" || status === "dispatching") {
    return "border-accent ring-2 ring-accent/35 animate-pulse";
  }
  if (status === "failed" || status === "blocked") return "border-error ring-2 ring-error/25";
  if (status === "awaiting_approval" || status === "recovery_required") return "border-warn ring-2 ring-warn/30";
  if (status === "skipped") return "opacity-55 border-dashed";
  return "";
}

type WorkflowEdgeData = {
  branchLabel?: string;
  onRemove?: (edgeId: string) => void;
  disabled?: boolean;
};

function defaultCanvasPosition(rank: number, column: number, orientation: CanvasOrientation): XYPosition {
  return orientation === "LR"
    ? { x: rank * 336 + 56, y: column * 176 + 56 }
    : { x: column * 308 + 56, y: rank * 196 + 56 };
}

function AssignmentNode({ data, selected }: NodeProps<CanvasNode>) {
  const { t } = useTranslation("pages");
  const flow = useReactFlow<CanvasNode>();
  const node = data.definition;
  const orientation = data.orientation;
  const horizontal = orientation === "LR";
  const isAgent = node.kind === "agent";
  const execStatus = data.executionStatus;
  const execRing = statusCardRing(execStatus);
  const visual = getWorkflowNodeVisual(node, 14);
  const httpPreviewUrl = node.kind === "http" ? (node.url || "https://…") : "";
  const hasFooterChips = Boolean(
    execStatus ||
      data.pinned ||
      node.when ||
      ("onError" in node && node.onError === "continue") ||
      (isAgent && node.viewpoint) ||
      ("model" in node && node.model.kind === "pinned") ||
      ("outputContract" in node &&
        node.outputContract &&
        (node.outputContract.artifacts.length > 0 || node.outputContract.requireEvidence)),
  );
  const titleText = describeWorkflowNodeTitle(node, t("workflows.dag.join"), t("workflows.selectExpert"));
  const badgeText = isAgent
    ? t("workflows.dag.expert")
    : node.kind === "template" && node.template === "join"
      ? t("workflows.dag.join")
      : visual.badgeText;

  const branchHandles =
    node.kind === "if_else"
      ? [
          ...node.branches.map((b, index) => ({
            id: b.id,
            label: b.label || b.id,
            condition: b.condition,
            isElse: false,
            index,
          })),
          {
            id: node.defaultBranchId,
            label: t("workflows.v2.elseBranch", { defaultValue: "Else" }),
            condition: "",
            isElse: true,
            index: node.branches.length,
          },
        ]
      : null;

  return (
    <div
      style={selected || execStatus ? undefined : visual.cardTintStyle}
      className={`group relative w-[272px] rounded-2xl border bg-surface/95 text-text backdrop-blur-xs transition-all duration-150 ${
        selected
          ? "border-accent ring-2 ring-accent/30 shadow-[0_12px_28px_-10px_color-mix(in_srgb,var(--accent)_35%,transparent)]"
          : execRing ||
            "shadow-[0_2px_10px_-3px_rgba(0,0,0,0.08),0_1px_2px_rgba(0,0,0,0.04)] hover:-translate-y-0.5 hover:shadow-[0_10px_24px_-8px_rgba(0,0,0,0.14)]"
      }`}
    >
      <Handle
        type="target"
        position={horizontal ? Position.Left : Position.Top}
        aria-label={t("workflows.canvas.inputHandle", { node: node.id })}
        style={{ backgroundColor: visual.accentColor }}
      />

      {/* Dify-style Header */}
      <div className="flex items-center gap-2.5 px-3.5 pt-3 pb-2">
        <span
          style={visual.iconBoxStyle}
          className="flex h-7 w-7 shrink-0 items-center justify-center rounded-xl"
        >
          {visual.icon}
        </span>
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-1.5">
            <span className="truncate text-xs font-semibold leading-tight text-text">{titleText}</span>
          </div>
          <span className="block truncate font-mono text-[10px] leading-tight text-muted">{node.id}</span>
        </div>
        <span
          style={visual.badgeStyle}
          className="shrink-0 rounded-md border px-1.5 py-0.5 text-[9px] font-semibold uppercase tracking-wider"
        >
          {badgeText}
        </span>
        {!data.disabled && (
          <button
            type="button"
            title={t("workflows.removeNode")}
            aria-label={t("workflows.removeNode")}
            onClick={(event) => {
              event.stopPropagation();
              void flow.deleteElements({ nodes: [{ id: node.id }] });
            }}
            className={`nodrag nopan flex h-5 w-5 shrink-0 items-center justify-center rounded-md text-muted transition-opacity hover:bg-error/10 hover:text-error ${
              selected ? "opacity-100" : "opacity-0 group-hover:opacity-100"
            }`}
          >
            <X size={12} />
          </button>
        )}
      </div>

      {/* Rich Typed Body Preview */}
      <div className="px-3 pb-3">
        {branchHandles ? (
          <div className="space-y-1.5">
            {branchHandles.map((b, idx) => (
              <div
                key={b.id}
                className="relative flex items-center justify-between gap-2 rounded-xl border border-border-faint bg-surface-2/65 px-2.5 py-1.5 text-[11px]"
              >
                <div className="flex min-w-0 items-center gap-1.5">
                  <span
                    className="h-1.5 w-1.5 shrink-0 rounded-full"
                    style={{ backgroundColor: b.isElse ? "var(--muted)" : "var(--warn)" }}
                  />
                  <span className="truncate font-medium text-text">{b.label}</span>
                </div>
                {b.condition && (
                  <code className="max-w-[115px] truncate rounded bg-surface px-1.5 py-0.5 font-mono text-[9px] text-muted">
                    {b.condition}
                  </code>
                )}
                {horizontal ? (
                  <Handle
                    type="source"
                    id={b.id}
                    position={Position.Right}
                    style={{
                      top: "50%",
                      right: -12,
                      backgroundColor: b.isElse ? "var(--muted)" : "var(--warn)",
                    }}
                    aria-label={`${node.id} branch ${b.id}`}
                  />
                ) : (
                  <Handle
                    type="source"
                    id={b.id}
                    position={Position.Bottom}
                    style={{
                      left: `${((idx + 0.5) / branchHandles.length) * 100}%`,
                      bottom: -6,
                      backgroundColor: b.isElse ? "var(--muted)" : "var(--warn)",
                    }}
                    aria-label={`${node.id} branch ${b.id}`}
                  />
                )}
              </div>
            ))}
          </div>
        ) : (
          <div className="rounded-xl border border-border-faint bg-surface-2/60 px-2.5 py-2">
            {node.kind === "http" ? (
              <div className="flex items-center gap-1.5">
                <span
                  style={getHttpMethodStyle(node.method)}
                  className="shrink-0 rounded px-1.5 py-0.5 font-mono text-[9px] font-semibold"
                >
                  {node.method}
                </span>
                <span className="truncate font-mono text-[11px] text-text">{httpPreviewUrl}</span>
              </div>
            ) : node.kind === "code" ? (
              <div className="space-y-1">
                <span className="inline-block rounded bg-surface px-1.5 py-0.5 font-mono text-[9px] font-semibold uppercase text-ok">
                  {node.language}
                </span>
                <p className="line-clamp-2 font-mono text-[10px] leading-snug text-muted">
                  {node.scriptPath || node.script || data.label}
                </p>
              </div>
            ) : node.kind === "loop" ? (
              <div className="space-y-1">
                <div className="flex items-center justify-between text-[10px]">
                  <span className="rounded bg-surface px-1.5 py-0.5 font-mono font-medium text-warn">
                    {node.mode}
                  </span>
                  <span className="font-mono text-muted">
                    {t("workflows.canvas.loopSummary", {
                      count: node.bodyNodes.length,
                      max: node.maxIterations,
                      defaultValue: "{{count}} step · max {{max}}",
                    })}
                  </span>
                </div>
                <p className="truncate font-mono text-[10px] text-muted">
                  {node.itemsExpr || node.conditionExpr || data.label}
                </p>
              </div>
            ) : (
              <p className="line-clamp-2 text-[11px] leading-relaxed text-text/90">{data.label}</p>
            )}
          </div>
        )}

        {/* Compact Capability / Status / Wiring Chips */}
        {hasFooterChips && (
          <div className="mt-2 flex flex-wrap items-center gap-1">
            {execStatus && (
              <span className="rounded-md bg-surface-2 px-1.5 py-0.5 text-[9px] font-semibold uppercase tracking-wider text-text">
                {t(`workflows.status.${execStatus}`, { defaultValue: execStatus })}
              </span>
            )}
            {data.pinned && (
              <span className="inline-flex items-center gap-0.5 rounded-md bg-ok/15 px-1.5 py-0.5 text-[9px] font-medium text-ok">
                <Pin size={9} />
                {t("workflows.studio.pinnedTag", { defaultValue: "Pinned" })}
              </span>
            )}
            {"onError" in node && node.onError === "continue" && (
              <span className="rounded-md bg-warn/15 px-1.5 py-0.5 font-mono text-[9px] text-warn">
                {t("workflows.studio.onErrorContinueTag", { defaultValue: "onError:continue" })}
              </span>
            )}
            {node.when && (
              <span className="rounded-md bg-warn/15 px-1.5 py-0.5 font-mono text-[9px] font-medium text-warn">
                {node.when.branchId}
              </span>
            )}
            {"model" in node && node.model.kind === "pinned" && (
              <span className="max-w-[140px] truncate rounded-md bg-surface-2 px-1.5 py-0.5 font-mono text-[9px] text-muted">
                {node.model.modelId.split("/").pop()}
              </span>
            )}
            {isAgent && node.viewpoint && (
              <span
                className="inline-flex items-center gap-0.5 rounded-md bg-surface-2 px-1.5 py-0.5 text-[9px] text-muted"
                title={node.viewpoint}
              >
                <Eye size={9} />
                {t("workflows.canvas.viewpointTag", { defaultValue: "Viewpoint" })}
              </span>
            )}
            {"outputContract" in node &&
              node.outputContract &&
              (node.outputContract.artifacts.length > 0 || node.outputContract.requireEvidence) && (
                <span className="inline-flex items-center gap-0.5 rounded-md bg-accent/10 px-1.5 py-0.5 text-[9px] text-accent">
                  <FileCheck2 size={9} />
                  {node.outputContract.artifacts.length > 0
                    ? `${node.outputContract.artifacts.length}`
                    : t("workflows.canvas.evidenceTag", { defaultValue: "Evidence" })}
                </span>
              )}
          </div>
        )}
      </div>

      {!branchHandles && (
        <Handle
          type="source"
          position={horizontal ? Position.Right : Position.Bottom}
          aria-label={t("workflows.canvas.outputHandle", { node: node.id })}
          style={{ backgroundColor: visual.accentColor }}
        />
      )}
    </div>
  );
}

function WorkflowEdge({
  id,
  sourceX,
  sourceY,
  targetX,
  targetY,
  sourcePosition,
  targetPosition,
  style,
  markerEnd,
  selected,
  data,
}: EdgeProps<Edge<WorkflowEdgeData>>) {
  const { t } = useTranslation("pages");
  const [edgePath, labelX, labelY] = getBezierPath({
    sourceX,
    sourceY,
    sourcePosition,
    targetX,
    targetY,
    targetPosition,
  });
  const branchLabel = data?.branchLabel;
  const strokeStyle = branchLabel
    ? { ...style, stroke: selected ? "var(--accent)" : "var(--warn)" }
    : style;

  return (
    <>
      <BaseEdge id={id} path={edgePath} markerEnd={markerEnd} style={strokeStyle} />
      {(branchLabel || (selected && !data?.disabled)) && (
        <EdgeLabelRenderer>
          <div
            style={{ transform: `translate(-50%, -50%) translate(${labelX}px,${labelY}px)` }}
            className="nodrag nopan pointer-events-auto absolute flex items-center gap-1"
          >
            {branchLabel && (
              <span className="rounded-full border border-warn/40 bg-surface/95 px-2 py-0.5 font-mono text-[10px] font-medium text-warn shadow-xs backdrop-blur-xs">
                {branchLabel}
              </span>
            )}
            {selected && !data?.disabled && data?.onRemove && (
              <button
                type="button"
                title={t("workflows.canvas.removeEdge")}
                aria-label={t("workflows.canvas.removeEdge")}
                onClick={(event) => {
                  event.stopPropagation();
                  data.onRemove?.(id);
                }}
                className="flex h-5 w-5 items-center justify-center rounded-full border border-error/40 bg-surface text-error shadow-sm hover:bg-error hover:text-accent-fg"
              >
                <X size={10} />
              </button>
            )}
          </div>
        </EdgeLabelRenderer>
      )}
    </>
  );
}

const nodeTypes = { workflow: AssignmentNode };
const edgeTypes = { workflow: WorkflowEdge };
const deleteKeys = ["Backspace", "Delete"];
const PANEL_TOP_LEFT = "top-left" as const;
const PANEL_BOTTOM_CENTER = "bottom-center" as const;

export function connectWorkflowNodes(
  definition: WorkflowDefinition,
  source: string,
  target: string,
  sourceHandle?: string | null,
): WorkflowDefinition {
  if (source === target) throw new Error("self");
  const destination = definition.nodes.find((node) => node.id === target);
  const srcNode = definition.nodes.find((node) => node.id === source);
  if (!destination || !srcNode) throw new Error("missing");
  if (destination.dependsOn.includes(source)) throw new Error("duplicate");
  const when = srcNode.kind === "if_else" && sourceHandle ? { sourceNode: source, branchId: sourceHandle } : destination.when;
  const nodes = definition.nodes.map((node) =>
    node.id === target
      ? { ...node, dependsOn: [...node.dependsOn, source], ...(when ? { when } : {}) }
      : node,
  );
  if (layoutDag(nodes).invalid) throw new Error("cycle");
  return { ...definition, nodes };
}

export function WorkflowCanvas(props: {
  definition: WorkflowDefinition;
  selectedNode: string | null;
  disabled: boolean;
  executions?: readonly WorkflowNodeExecution[];
  pinnedNodeIds?: readonly string[];
  onChange: (definition: WorkflowDefinition) => void;
  onSelectNode: (id: string | null) => void;
  onAdd: (item: WorkflowPaletteItem, position: XYPosition) => void;
  onError: (message: string) => void;
}) {
  return (
    <ReactFlowProvider>
      <Canvas {...props} />
    </ReactFlowProvider>
  );
}

function Canvas({
  definition,
  selectedNode,
  disabled,
  executions,
  pinnedNodeIds,
  onChange,
  onSelectNode,
  onAdd,
  onError,
}: Parameters<typeof WorkflowCanvas>[0]) {
  const { t } = useTranslation("pages");
  const flow = useReactFlow<CanvasNode>();
  const { zoom } = useViewport();
  const canvasRef = useRef<HTMLDivElement>(null);
  const graph = useMemo(() => layoutDag(definition.nodes), [definition.nodes]);
  const [nodes, setNodes] = useState<CanvasNode[]>([]);
  const [edges, setEdges] = useState<Edge<WorkflowEdgeData>[]>([]);
  const [selectedEdge, setSelectedEdge] = useState<Edge | null>(null);
  const [connectionError, setConnectionError] = useState<string | null>(null);
  const [isDragOver, setIsDragOver] = useState(false);
  const [orientation, setOrientation] = useState<CanvasOrientation>("LR");

  useEffect(() => {
    const element = canvasRef.current;
    if (!element) return;
    let width = element.clientWidth;
    let frame = 0;
    const observer = new ResizeObserver((entries) => {
      const next = entries[0]?.contentRect.width ?? width;
      if (width > 0 && next > 0 && Math.abs(next - width) > 1) {
        cancelAnimationFrame(frame);
        frame = requestAnimationFrame(() => {
          frame = requestAnimationFrame(() => {
            void flow.fitView({ padding: 0.2, maxZoom: 1 });
          });
        });
      }
      width = next;
    });
    observer.observe(element);
    return () => {
      observer.disconnect();
      cancelAnimationFrame(frame);
    };
  }, [flow]);

  const removeEdges = useCallback(
    (removed: { source: string; target: string }[]) => {
      onChange({
        ...definition,
        nodes: definition.nodes.map((node) => ({
          ...node,
          dependsOn: node.dependsOn.filter(
            (source) => !removed.some((edge) => edge.source === source && edge.target === node.id),
          ),
          ...(node.when && removed.some((edge) => edge.source === node.when?.sourceNode && edge.target === node.id)
            ? { when: null }
            : {}),
        })),
      });
      setSelectedEdge(null);
      setConnectionError(null);
    },
    [definition, onChange],
  );

  useEffect(() => {
    const statusMap = new Map(executions?.map((e) => [e.node.id, e.status]));
    const pinnedSet = new Set(pinnedNodeIds ?? []);
    setNodes(
      graph.positions.map(({ node, rank, column }) => ({
        id: node.id,
        type: "workflow",
        position: definition.canvas?.positions[node.id] ?? defaultCanvasPosition(rank, column, orientation),
        selected: selectedNode === node.id,
        data: {
          definition: node,
          orientation,
          disabled,
          executionStatus: statusMap.get(node.id),
          pinned: pinnedSet.has(node.id),
          label: t(`workflows.steps.${node.id}`, {
            defaultValue: describeWorkflowNodeSummary(node, t("workflows.dag.join")) || node.id,
          }),
        },
      })),
    );
    setEdges(
      definition.nodes.flatMap((node) =>
        node.dependsOn.map((source) => {
          const branchLabel = node.when?.sourceNode === source ? node.when.branchId : undefined;
          const targetStatus = statusMap.get(node.id);
          const sourceStatus = statusMap.get(source);
          const animated = Boolean(
            executions &&
              (targetStatus === "running" ||
                targetStatus === "preparing" ||
                targetStatus === "dispatching" ||
                (sourceStatus === "complete" && targetStatus === "queued")),
          );
          const id = `${source}->${node.id}`;
          return {
            id,
            type: "workflow",
            source,
            ...(branchLabel ? { sourceHandle: branchLabel } : {}),
            target: node.id,
            animated,
            markerEnd: { type: MarkerType.ArrowClosed, width: 16, height: 16 },
            selected: selectedEdge?.id === id,
            data: {
              branchLabel,
              disabled,
              onRemove: () => removeEdges([{ source, target: node.id }]),
            },
          };
        }),
      ),
    );
  }, [definition, disabled, executions, graph, orientation, pinnedNodeIds, removeEdges, selectedEdge?.id, selectedNode, t]);

  const applyAutoLayout = useCallback(
    (nextOrientation: CanvasOrientation) => {
      const positions = Object.fromEntries(
        graph.positions.map(({ node, rank, column }) => [
          node.id,
          defaultCanvasPosition(rank, column, nextOrientation),
        ]),
      );
      onChange({ ...definition, canvas: { positions } });
      requestAnimationFrame(() => void flow.fitView({ padding: 0.22, maxZoom: 1, duration: 240 }));
    },
    [definition, flow, graph.positions, onChange],
  );

  const connect = (connection: Connection) => {
    try {
      onChange(connectWorkflowNodes(definition, connection.source, connection.target, connection.sourceHandle));
      setConnectionError(null);
    } catch (reason) {
      const code = reason instanceof Error ? reason.message : "missing";
      setConnectionError(
        code === "self"
          ? t("workflows.canvas.errors.self")
          : code === "duplicate"
            ? t("workflows.canvas.errors.duplicate")
            : code === "cycle"
              ? t("workflows.canvas.errors.cycle")
              : t("workflows.canvas.errors.missing"),
      );
    }
  };

  const handleDragOver = (event: DragEvent<HTMLDivElement>) => {
    if (disabled) return;
    event.preventDefault();
    event.dataTransfer.dropEffect = "copy";
    if (!isDragOver) setIsDragOver(true);
  };

  const handleDragLeave = (event: DragEvent<HTMLDivElement>) => {
    if (event.currentTarget.contains(event.relatedTarget as globalThis.Node | null)) return;
    setIsDragOver(false);
  };

  const handleDrop = (event: DragEvent<HTMLDivElement>) => {
    event.preventDefault();
    setIsDragOver(false);
    if (disabled) return;
    try {
      let item: unknown = getActivePaletteDragItem();
      if (!item) {
        const raw =
          event.dataTransfer.getData(WORKFLOW_PALETTE_TYPE) || event.dataTransfer.getData("text/plain");
        if (raw) item = JSON.parse(raw);
      }
      if (typeof item !== "object" || item === null || !("kind" in item)) return;
      const paletteItem = item as WorkflowPaletteItem;
      const position = flow.screenToFlowPosition({ x: event.clientX, y: event.clientY });
      if (paletteItem.kind === "module" && "id" in paletteItem && typeof paletteItem.id === "string") {
        onAdd({ kind: "module", id: paletteItem.id }, position);
      } else if (paletteItem.kind !== "module") {
        onAdd({ kind: paletteItem.kind }, position);
      }
    } catch {
      onError(t("workflows.canvas.errors.module"));
    } finally {
      setActivePaletteDragItem(null);
    }
  };

  return (
    <section
      aria-label={t("workflows.canvas.title")}
      className="relative flex min-h-[480px] lg:min-h-0 lg:h-full min-w-0 flex-1 flex-col overflow-hidden bg-bg"
    >
      <div
        ref={canvasRef}
        className={`workflow-canvas relative min-h-[420px] flex-1 w-full min-w-0 transition-all ${
          isDragOver ? "ring-2 ring-inset ring-accent/60 bg-accent/5" : ""
        }`}
        onDragEnter={handleDragOver}
        onDragOver={handleDragOver}
        onDragLeave={handleDragLeave}
        onDrop={handleDrop}
      >
        {definition.nodes.length === 0 && !isDragOver && (
          <div className="pointer-events-none absolute inset-0 z-10 flex items-center justify-center p-6">
            <div className="max-w-sm rounded-2xl border border-dashed border-border bg-surface/90 px-6 py-5 text-center shadow-sm backdrop-blur-xs">
              <MousePointerClick size={22} className="mx-auto mb-2 text-accent/80" />
              <p className="text-xs font-medium leading-relaxed text-text">{t("workflows.canvas.empty")}</p>
            </div>
          </div>
        )}

        {isDragOver && (
          <div className="pointer-events-none absolute inset-0 z-20 flex items-center justify-center bg-accent/5 backdrop-blur-[1px]">
            <div className="flex items-center gap-2.5 rounded-2xl border-2 border-dashed border-accent bg-surface px-5 py-3.5 shadow-xl">
              <Plus size={18} className="animate-pulse text-accent" />
              <span className="text-xs font-medium text-text">
                {t("workflows.canvas.dropHere", { defaultValue: "Release to place component at cursor" })}
              </span>
            </div>
          </div>
        )}

        <ReactFlow<CanvasNode, Edge<WorkflowEdgeData>>
          nodes={nodes}
          edges={edges}
          nodeTypes={nodeTypes}
          edgeTypes={edgeTypes}
          onNodesChange={(changes) => setNodes((current) => applyNodeChanges(changes, current))}
          onEdgesChange={(changes) => setEdges((current) => applyEdgeChanges(changes, current))}
          onConnect={connect}
          onDelete={({ nodes: removed, edges: removedEdges }) => {
            const ids = new Set(removed.map((node) => node.id));
            onChange({
              ...definition,
              nodes: definition.nodes
                .filter((node) => !ids.has(node.id))
                .map((node) => ({
                  ...node,
                  dependsOn: node.dependsOn.filter(
                    (id) => !ids.has(id) && !removedEdges.some((edge) => edge.source === id && edge.target === node.id),
                  ),
                  ...(node.when &&
                  (ids.has(node.when.sourceNode) ||
                    removedEdges.some((edge) => edge.source === node.when?.sourceNode && edge.target === node.id))
                    ? { when: null }
                    : {}),
                })),
              canvas: {
                positions: Object.fromEntries(
                  Object.entries(definition.canvas?.positions ?? {}).filter(([id]) => !ids.has(id)),
                ),
              },
            });
            if (removed.length) onSelectNode(null);
            setSelectedEdge(null);
          }}
          onNodeClick={(_, node) => {
            setSelectedEdge(null);
            onSelectNode(node.id);
          }}
          onEdgeClick={(_, edge) => {
            setSelectedEdge(edge);
            onSelectNode(null);
          }}
          onPaneClick={() => {
            setSelectedEdge(null);
            onSelectNode(null);
          }}
          onNodeDragStop={(_, node) =>
            onChange({
              ...definition,
              canvas: { positions: { ...definition.canvas?.positions, [node.id]: node.position } },
            })
          }
          nodesDraggable={!disabled}
          nodesConnectable={!disabled}
          edgesFocusable={!disabled}
          deleteKeyCode={disabled ? null : deleteKeys}
          fitView
          fitViewOptions={{ maxZoom: 1, padding: 0.22 }}
          minZoom={0.25}
          maxZoom={2}
          connectOnClick
          proOptions={{ hideAttribution: true }}
          aria-label={t("workflows.canvas.title")}
        >
          <Background variant={BackgroundVariant.Dots} gap={18} size={1.2} />

          {/* Top-Left Frosted Floating Node Quick-Jump Pill */}
          <Panel position={PANEL_TOP_LEFT} className="!m-3">
            <div className="flex flex-wrap items-center gap-2 rounded-full border border-border/80 bg-surface/90 px-3 py-1.5 shadow-sm backdrop-blur-md">
              <span className="rounded-full bg-surface-2 px-2 py-0.5 font-mono text-[10px] font-medium text-muted">
                {t("workflows.dag.nodeCount", { count: definition.nodes.length })}
              </span>
              {(definition.inputsSchema?.length ?? 0) > 0 && (
                <span className="rounded-full border border-accent/30 bg-accent/10 px-2 py-0.5 font-mono text-[10px] font-medium text-accent">
                  {t("workflows.studio.inputsCountBadge", {
                    count: definition.inputsSchema?.length ?? 0,
                    defaultValue: "{{count}} inputs",
                  })}
                </span>
              )}
              <select
                aria-label={t("workflows.canvas.selectNode")}
                disabled={disabled}
                className="max-w-[168px] bg-transparent font-mono text-[11px] text-text outline-none focus:text-accent"
                value={selectedNode ?? ""}
                onChange={(event) => {
                  setSelectedEdge(null);
                  onSelectNode(event.target.value || null);
                }}
              >
                <option value="">{t("workflows.canvas.selectNode")}</option>
                {definition.nodes.map((node) => (
                  <option key={node.id} value={node.id}>
                    {node.id}
                  </option>
                ))}
              </select>
            </div>
          </Panel>

          {/* Bottom-Center Dify / n8n Frosted Glass Canvas HUD Dock */}
          <Panel position={PANEL_BOTTOM_CENTER} className="!mb-3">
            <div className="flex flex-wrap items-center gap-1 rounded-full border border-border/80 bg-surface/92 px-2 py-1 shadow-lg backdrop-blur-md">
              <button
                type="button"
                onClick={() => void flow.zoomOut({ duration: 150 })}
                title={t("workflows.canvas.zoomOut", { defaultValue: "Zoom out" })}
                aria-label={t("workflows.canvas.zoomOut", { defaultValue: "Zoom out" })}
                className="flex h-7 w-7 items-center justify-center rounded-full text-muted hover:bg-surface-2 hover:text-text"
              >
                <Minus size={13} />
              </button>
              <button
                type="button"
                onClick={() => void flow.zoomTo(1, { duration: 150 })}
                title={t("workflows.canvas.resetZoom", { defaultValue: "Reset zoom" })}
                className="min-w-[44px] rounded-full px-1.5 py-1 text-center font-mono text-[11px] font-medium text-text hover:bg-surface-2"
              >
                {Math.round(zoom * 100)}%
              </button>
              <button
                type="button"
                onClick={() => void flow.zoomIn({ duration: 150 })}
                title={t("workflows.canvas.zoomIn", { defaultValue: "Zoom in" })}
                aria-label={t("workflows.canvas.zoomIn", { defaultValue: "Zoom in" })}
                className="flex h-7 w-7 items-center justify-center rounded-full text-muted hover:bg-surface-2 hover:text-text"
              >
                <Plus size={13} />
              </button>
              <span className="mx-1 h-4 w-px bg-border" aria-hidden={true} />
              <button
                type="button"
                disabled={disabled || definition.nodes.length === 0}
                onClick={() => {
                  const next = orientation === "LR" ? "TB" : "LR";
                  setOrientation(next);
                  applyAutoLayout(next);
                }}
                title={t("workflows.canvas.toggleDirection", { defaultValue: "Toggle horizontal / vertical flow" })}
                aria-label={t("workflows.canvas.toggleDirection", { defaultValue: "Toggle horizontal / vertical flow" })}
                className="inline-flex h-7 items-center gap-1 rounded-full px-2 text-[11px] font-medium text-muted hover:bg-surface-2 hover:text-text disabled:opacity-40"
              >
                {orientation === "LR" ? <ArrowLeftRight size={12} /> : <ArrowDownUp size={12} />}
                <span className="hidden md:inline font-mono text-[10px]">{orientation}</span>
              </button>
              <button
                type="button"
                disabled={disabled || definition.nodes.length === 0}
                onClick={() => applyAutoLayout(orientation)}
                title={t("workflows.canvas.autoLayout", { defaultValue: "Auto layout" })}
                className="inline-flex h-7 items-center gap-1 rounded-full px-2.5 text-[11px] font-medium text-text hover:bg-surface-2 disabled:opacity-40"
              >
                <LayoutGrid size={12} />
                <span className="hidden sm:inline">{t("workflows.canvas.autoLayout", { defaultValue: "Auto layout" })}</span>
              </button>
              <button
                type="button"
                disabled={definition.nodes.length === 0}
                onClick={() => void flow.fitView({ padding: 0.22, maxZoom: 1, duration: 200 })}
                title={t("workflows.canvas.fitView", { defaultValue: "Fit view" })}
                className="inline-flex h-7 items-center gap-1 rounded-full px-2.5 text-[11px] font-medium text-text hover:bg-surface-2 disabled:opacity-40"
              >
                <Maximize2 size={12} />
                <span className="hidden sm:inline">{t("workflows.canvas.fitView", { defaultValue: "Fit view" })}</span>
              </button>
              <button
                type="button"
                disabled={disabled || !selectedEdge}
                onClick={() => {
                  if (selectedEdge) removeEdges([selectedEdge]);
                }}
                title={t("workflows.canvas.removeEdge")}
                className={`inline-flex h-7 items-center gap-1 rounded-full px-2.5 text-[11px] font-medium transition-colors disabled:opacity-35 ${
                  selectedEdge ? "bg-error/12 text-error hover:bg-error/20" : "text-muted hover:bg-surface-2 hover:text-text"
                }`}
              >
                <Trash2 size={12} />
                <span className="hidden sm:inline">{t("workflows.canvas.removeEdge")}</span>
              </button>
            </div>
          </Panel>

          <MiniMap
            pannable
            zoomable
            className="hidden sm:block !m-3 !h-24 !w-36"
            aria-label={t("workflows.canvas.minimap", { defaultValue: "Workflow minimap" })}
          />
        </ReactFlow>
      </div>

      {connectionError && (
        <p role="alert" className="shrink-0 border-t border-error/30 bg-error/5 px-4 py-2 text-xs text-error">
          {connectionError}
        </p>
      )}
      {graph.invalid && (
        <p role="alert" className="shrink-0 border-t border-warn/30 bg-warn/5 px-4 py-2 text-xs text-warn">
          {t("workflows.dag.invalid")}
        </p>
      )}
    </section>
  );
}
