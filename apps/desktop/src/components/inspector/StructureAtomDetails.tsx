import { useTranslation } from "react-i18next";
import type { Vector3 } from "@/lib/crystal";

type AtomDetails = { element: string; sourceIndex: number; cartesian: Vector3; label?: string;
  fractional?: Vector3; occupancy?: number | null; image?: Vector3; symmetryId?: string | null };

export interface AtomPointer { x: number; y: number }

export function atomPointer(node: HTMLElement | null, event: MouseEvent | undefined): AtomPointer | undefined {
  if (!node || !event || !Number.isFinite(event.clientX) || !Number.isFinite(event.clientY)) return;
  const rect = node.getBoundingClientRect();
  return { x: Math.max(8, Math.min(event.clientX - rect.left + 12, rect.width - 224)),
    y: Math.max(8, Math.min(event.clientY - rect.top + 12, rect.height - 162)) };
}

export function StructureAtomDetails({ atom, pointer, onClose }: { atom: AtomDetails; pointer?: AtomPointer; onClose?: () => void }) {
  const { t } = useTranslation("inspector");
  const format = (position: Vector3) => position.map((value) => Number(value.toFixed(4))).join(", ");
  return (
    <div role={onClose ? "region" : "tooltip"} aria-label={t("structureScene.atomDetails")}
      className={`absolute z-10 max-w-[calc(100%-1rem)] rounded-input bg-slate-950/95 px-3 py-2 text-xs leading-relaxed text-white shadow-card ${onClose ? "bottom-2 right-2" : "pointer-events-none"}`}
      style={pointer ? { left: pointer.x, top: pointer.y } : undefined}>
      <div className="flex items-start justify-between gap-2">
        <strong>{t("crystal.selectedAtom", { index: atom.sourceIndex + 1, element: atom.element })}</strong>
        {onClose && <button type="button" aria-label={t("structureScene.closeAtomDetails")} onClick={onClose} className="px-1">×</button>}
      </div>
      {atom.label && atom.label !== atom.element && <div>{atom.label}</div>}
      <div>{t("structureScene.cartesian")}{" · "}{format(atom.cartesian)} Å</div>
      {atom.fractional && <div>{t("structureScene.fractional")}{" · "}{format(atom.fractional)}</div>}
      {atom.occupancy !== undefined && <div>{t("crystal.occupancy")}{" · "}{atom.occupancy ?? t("crystal.unspecified")}</div>}
      {atom.image && <div>{t("structureScene.image")}{" · "}{format(atom.image)}</div>}
      {atom.symmetryId && <div>{t("structureScene.symmetryOperation")}{" · "}{atom.symmetryId}</div>}
    </div>
  );
}
