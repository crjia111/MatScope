import { useEffect, useMemo, useRef, useState } from "react";
import type { AtomSpec, ColorSpec, GLViewer } from "3dmol";
import { useTranslation } from "react-i18next";
import { CRYSTAL_LIMITS, fractionalToCartesian, type CrystalDocument, type Vector3 } from "@/lib/crystal";
import { crystalConnections, crystalRenderBasis, crystalScene, type ConnectionMode, type CrystalRepetitions } from "@/lib/crystalScene";
import { atomPointer, StructureAtomDetails, type AtomPointer } from "./StructureAtomDetails";

const BUTTON = "rounded-input border border-border px-2 py-1 text-xs hover:bg-surface-2 disabled:opacity-50";
const SELECT = "rounded-input border border-border bg-surface px-1 py-1 text-xs";
const CELL_CORNERS: Vector3[] = [[0, 0, 0], [0, 0, 1], [0, 1, 0], [0, 1, 1], [1, 0, 0], [1, 0, 1], [1, 1, 0], [1, 1, 1]];
const AXIS_COLORS = ["#b91c1c", "#15803d", "#1d4ed8"];
const AXIS_LABELS = ["a", "b", "c"];
const ELEMENT_STYLE = { colorscheme: "Jmol" };
const point = ([x, y, z]: Vector3) => ({ x, y, z });

function legendColor(color: ColorSpec | undefined) {
  if (typeof color === "string") return color;
  return `#${(typeof color === "number" ? color : 0x909090).toString(16).padStart(6, "0")}`;
}

export function CrystalScene({ document: doc, selected, onSelect, filename }: { document: CrystalDocument; selected: number; onSelect: (index: number) => void; filename: string }) {
  const { t } = useTranslation("inspector");
  const container = useRef<HTMLDivElement>(null);
  const viewerRef = useRef<GLViewer | null>(null);
  const initialView = useRef<ReturnType<GLViewer["getView"]>>();
  const colors = useRef<Partial<Record<string, ColorSpec>>>({});
  const [repetitions, setRepetitions] = useState<CrystalRepetitions>(1);
  const [style, setStyle] = useState<"ballStick" | "atoms">("ballStick");
  const [mode, setMode] = useState<ConnectionMode>("neighbors");
  const [showBoundary, setShowBoundary] = useState(false);
  const [showAxes, setShowAxes] = useState(true);
  const [hover, setHover] = useState<{ index: number; pointer?: AtomPointer } | null>(null);
  const [pinned, setPinned] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [exportError, setExportError] = useState(false);
  const [rendering, setRendering] = useState(true);

  const basis = useMemo(() => crystalRenderBasis(doc), [doc]);
  const graph = useMemo(() => crystalConnections(doc, basis, mode), [doc, basis, mode]);
  const canRepeat = basis.sites.length * 8 <= CRYSTAL_LIMITS.displayAtoms;
  const repeat = canRepeat ? repetitions : 1;
  const atoms = useMemo(() => crystalScene(doc, basis.sites, graph.edges, repeat, showBoundary), [doc, basis, graph, repeat, showBoundary]);
  const elements = useMemo(() => [...new Set(doc.atoms.map(({ element }) => element))].sort(), [doc.atoms]);

  useEffect(() => {
    if (!canRepeat) setRepetitions(1);
  }, [canRepeat]);

  useEffect(() => {
    const node = container.current;
    return () => {
      viewerRef.current?.clear();
      viewerRef.current = null;
      initialView.current = undefined;
      node?.replaceChildren();
    };
  }, []);

  useEffect(() => {
    const node = container.current;
    if (!node) return;
    let cancelled = false;
    setRendering(true);
    setError(null);
    setHover(null);
    setPinned(null);
    void (async () => {
      try {
        const mol = await import("3dmol");
        if (cancelled) return;
        if (!viewerRef.current) {
          const canvas = document.createElement("canvas");
          if (!(canvas.getContext("webgl2") ?? canvas.getContext("webgl"))) throw new Error(t("crystal.webglUnavailable"));
          viewerRef.current = mol.createViewer(node, { backgroundColor: "white" });
          initialView.current = viewerRef.current.getView();
          colors.current = mol.elementColors.Jmol;
        }
        const viewer = viewerRef.current;
        const previousView = viewer.selectedAtoms({}).length ? viewer.getView() : undefined;
        viewer.clear();
        const model = viewer.addModel();
        model.addAtoms(atoms.map((atom, i) => ({ elem: atom.element, ...point(atom.cartesian), serial: i, index: i,
          bonds: atom.bonds, bondOrder: atom.bondOrder, properties: { sourceIndex: atom.sourceIndex } })));
        viewer.setClickable({}, true, (atom: AtomSpec) => {
          const sourceIndex = atom.properties?.sourceIndex;
          if (typeof sourceIndex !== "number" || !doc.atoms[sourceIndex]) return;
          setPinned(typeof atom.serial === "number" ? atom.serial : null);
          onSelect(sourceIndex);
        });
        viewer.setHoverDuration(70);
        viewer.setHoverable({}, true, (atom: AtomSpec, _viewer: GLViewer, event?: MouseEvent) => {
          if (typeof atom.serial === "number" && atoms[atom.serial]) {
            setHover({ index: atom.serial, pointer: atomPointer(node, event) });
          }
        }, () => setHover(null));

        const corner = (p: Vector3) => point(fractionalToCartesian([p[0] * repeat, p[1] * repeat, p[2] * repeat], doc.lattice));
        CELL_CORNERS.forEach((a, index) => CELL_CORNERS.slice(index + 1).forEach((b) => {
          if (a.filter((value, axis) => value !== b[axis]).length === 1) viewer.addLine({ start: corner(a), end: corner(b), color: "#64748b" });
        }));
        if (showAxes) {
          const scale = Math.min(...doc.lattice.map((axis) => Math.hypot(...axis))) * 0.22;
          doc.lattice.forEach(([x, y, z], i) => {
            const factor = scale / Math.hypot(x, y, z);
            viewer.addArrow({ start: point([0, 0, 0]), end: point([x * factor, y * factor, z * factor]),
              radius: scale * 0.045, color: AXIS_COLORS[i] });
          });
        }
        if (previousView) viewer.setView(previousView);
        else viewer.zoomTo();
      } catch (cause) {
        if (!cancelled) setError(cause instanceof Error ? cause.message : String(cause));
      } finally {
        if (!cancelled) setRendering(false);
      }
    })();
    return () => { cancelled = true; };
  }, [doc, atoms, repeat, showAxes, onSelect, t]);

  useEffect(() => {
    const viewer = viewerRef.current;
    if (!viewer || rendering || error) return;
    const stick = style === "ballStick" ? { stick: { ...ELEMENT_STYLE, radius: 0.095 } } : {};
    const sphere = (radius: number) => ({ ...stick, sphere: { ...ELEMENT_STYLE, radius } });
    viewer.setStyle({}, sphere(0.30));
    viewer.setStyle({ properties: { sourceIndex: selected } }, sphere(0.375));
    if (hover) viewer.setStyle({ serial: hover.index }, sphere(0.43));
    viewer.render();
  }, [selected, hover, style, rendering, error]);

  useEffect(() => {
    const node = container.current;
    if (!node || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(() => { viewerRef.current?.resize(); viewerRef.current?.render(); });
    observer.observe(node);
    return () => observer.disconnect();
  }, []);

  const hovered = hover && atoms[hover.index];
  const selectedAtom = pinned === null ? undefined : atoms[pinned];
  function saveImage() {
    const viewer = viewerRef.current;
    if (!viewer) return;
    try {
      const link = document.createElement("a");
      link.href = viewer.pngURI();
      if (!link.href.startsWith("data:image/png")) throw new Error("Missing PNG image");
      link.download = `${filename.split(/[/\\]/).pop() ?? filename}.png`;
      link.click();
      setExportError(false);
    } catch {
      setExportError(true);
    }
  }

  return <div className="shrink-0 border-b border-border">
    <div className="flex flex-wrap items-center gap-x-3 gap-y-1 bg-surface px-3 py-2 text-xs text-text">
      <label className="flex items-center gap-1">{t("crystal.periodicCopies")} <select value={repeat} className={SELECT}
        onChange={(event) => setRepetitions(event.target.value === "2" ? 2 : 1)}>
        <option value="1">{t("crystal.singleCell")}</option><option value="2" disabled={!canRepeat}>{t("crystal.supercell")}</option>
      </select></label>
      <label className="flex items-center gap-1">{t("structureScene.style")} <select value={style} className={SELECT}
        onChange={(event) => setStyle(event.target.value === "atoms" ? "atoms" : "ballStick")}>
        <option value="ballStick">{t("structureScene.ballStick")}</option><option value="atoms">{t("structureScene.atomsOnly")}</option>
      </select></label>
      {style === "ballStick" && <label className="flex items-center gap-1">{t("structureScene.connections")} <select
        value={graph.source === "file" ? "file" : mode} className={SELECT} disabled={graph.source === "file"}
        onChange={(event) => setMode(event.target.value === "molecular" ? "molecular" : "neighbors")}>
        {graph.source === "file" && <option value="file">{t("structureScene.fileConnections")}</option>}
        <option value="neighbors">{t("structureScene.inferredNeighbors")}</option><option value="molecular">{t("structureScene.inferredMolecular")}</option>
      </select></label>}
      <label className="flex items-center gap-1"><input type="checkbox" checked={showBoundary} onChange={(event) => setShowBoundary(event.target.checked)} />{t("structureScene.boundaryNeighbors")}</label>
      <label className="flex items-center gap-1"><input type="checkbox" checked={showAxes} onChange={(event) => setShowAxes(event.target.checked)} />{t("structureScene.axes")}</label>
      <button type="button" className={BUTTON} disabled={rendering || Boolean(error)} onClick={() => {
        const viewer = viewerRef.current;
        if (!viewer) return;
        if (initialView.current) viewer.setView(initialView.current);
        viewer.zoomTo();
        viewer.render();
      }}>{t("crystal.resetView")}</button>
      <button type="button" className={BUTTON} disabled={rendering || Boolean(error)} onClick={saveImage}>{t("structureScene.saveImage")}</button>
    </div>
    <div className="relative h-[clamp(290px,48vh,520px)] overflow-hidden bg-white">
      <div ref={container} className="absolute inset-0 cursor-grab touch-none active:cursor-grabbing"
        aria-label={t("crystal.viewer", { filename })} onPointerLeave={() => setHover(null)} onPointerDown={() => setHover(null)} />
      {hovered && <StructureAtomDetails atom={hovered} pointer={hover.pointer} />}
      {!hovered && selectedAtom && selectedAtom.sourceIndex === selected && <StructureAtomDetails atom={selectedAtom} onClose={() => setPinned(null)} />}
      {showAxes && !error && !rendering && <div className="pointer-events-none absolute bottom-2 left-2 flex gap-2 rounded bg-white/90 px-2 text-xs font-medium" aria-label={t("structureScene.axes")}>
        {AXIS_LABELS.map((axis, i) => <span key={axis} style={{ color: AXIS_COLORS[i] }}>{axis}</span>)}
      </div>}
    </div>
    <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1 bg-surface px-3 py-2 text-xs text-muted">
      <div>
        <p>{rendering ? t("crystal.rendering") : error ?? t("crystal.displayAtoms", { count: atoms.length })}</p>
        {basis.expanded && <p>{t("structureScene.symmetryExpanded")}</p>}
        {doc.warnings.includes("unknownSymmetry") && !basis.canExpand && <p>{t("structureScene.symmetryUnavailable")}</p>}
        {style === "ballStick" && graph.source === "unavailable" && <p>{t("structureScene.connectionsUnavailable")}</p>}
        {style === "ballStick" && graph.source !== "unavailable" && atoms.every((atom) => !atom.bonds.length) && <p>{t("structureScene.noVisibleConnections")}</p>}
        {exportError && <p role="alert">{t("structureScene.imageFailed")}</p>}
      </div>
      {!error && !rendering && <ul aria-label={t("structureScene.elementLegend")} className="flex flex-wrap gap-1">
        {elements.map((element) => <li key={element} className="flex items-center gap-1 rounded border border-border px-1.5 py-0.5">
          <span className="h-2.5 w-2.5 rounded-full border border-black/25" style={{ backgroundColor: legendColor(colors.current[element]) }} />{element}
        </li>)}
      </ul>}
    </div>
  </div>;
}
