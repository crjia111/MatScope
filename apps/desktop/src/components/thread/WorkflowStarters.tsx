import { useTranslation } from "react-i18next";
import { Atom, BookOpen, ChevronRight, Database, Layers3 } from "lucide-react";
import { toast } from "@/lib/toast";
import { cn } from "@/lib/cn";

export interface WorkflowStarter {
  id: string;
  icon: React.ReactNode;
  /** Sent to the agent as-is — content, not UI copy, so it is never translated.
   *  The card's display title/description live in `session:starters.<id>.*`. */
  prompt: string;
  command?: string;
  /** Side effect to run before sending the prompt (e.g. install example files). */
  prepare?: () => Promise<void>;
}

/** One-click research prompts that route common materials workflows through
 * the agent's installed skills and preserve their outputs in the workspace. */
export const WORKFLOW_STARTERS: WorkflowStarter[] = [
  {
    id: "structure",
    icon: <Atom size={17} strokeWidth={1.75} />,
    prompt:
      "Help me generate and calculate candidate material structures. Start by clarifying the composition, " +
      "symmetry and calculation target; use the crystal-generation skill for bounded candidate generation, " +
      "validate each CIF, then use structure-optimization for energy or relaxation calculations. Preserve " +
      "original structures, parameters, model provenance and actual output paths in the workspace.",
  },
  {
    id: "literature",
    icon: <BookOpen size={17} strokeWidth={1.75} />,
    prompt:
      "Search the scientific literature for my research question using the literature-search skill. Preserve " +
      "queries, sources, stable paper IDs, access limits and source failures; save a source-linked paper " +
      "catalog in the workspace and distinguish metadata or abstracts from full-text evidence.",
  },
  {
    id: "database",
    icon: <Database size={17} strokeWidth={1.75} />,
    prompt:
      "Query materials databases for structures and properties relevant to my question. Use materials-search " +
      "with the elements or exact formulas and sources I provide, preserve source records and CIF provenance, " +
      "keep phases distinct, and write materials.json with actual returned artifacts and units. Do not infer " +
      "synthesis or measured properties from database presence alone.",
  },
  {
    id: "materials-research",
    icon: <Layers3 size={17} strokeWidth={1.75} />,
    command: "materials-workflow",
    prompt:
      "Coordinate a materials research workflow for my question. Search and assess relevant literature, " +
      "retrieve or generate candidate structures, run only supported calculations on validated inputs, and " +
      "produce an evidence-linked report. For an integrated thermal-conductivity goal, load materials-research, " +
      "collect the research constraints and use start_thermal_research. Keep database records, generated candidates, calculations and " +
      "limitations separate; record actual artifacts and never fabricate a structure, run or source.",
  },
];

/**
 * Empty-session welcome: a quiet, centered composition in the app's paper
 * aesthetic. The conversation is the point, so the copy invites a message
 * first; the starters below are an optional on-ramp, not a dashboard.
 */
export function WorkflowStarters({
  onPick,
  showCards = true,
}: {
  onPick: (prompt: string, command?: string) => void;
  /** False when the pane is too short for the cards (a stacked split): only
   *  the invitation stays, and nothing makes the welcome scroll. */
  showCards?: boolean;
}) {
  const { t } = useTranslation(["session", "common"]);
  // Display copy per starter id — t()'s generated key type rejects a dynamic
  // `starters.${id}.title` template, so each card's copy is looked up by id
  // from this literal-keyed map instead.
  const starterCopy: Record<string, { title: string; description: string }> = {
    structure: { title: t("starters.structure.title"), description: t("starters.structure.description") },
    literature: { title: t("starters.literature.title"), description: t("starters.literature.description") },
    database: { title: t("starters.database.title"), description: t("starters.database.description") },
    "materials-research": {
      title: t("starters.materials-research.title"),
      description: t("starters.materials-research.description"),
    },
  };
  return (
    <div className={cn("flex flex-col items-center justify-center", showCards ? "min-h-[62vh]" : "py-6")}>
      <div className="w-full max-w-[500px]">
        <div className="text-center">
          <div className="text-[10.5px] font-medium uppercase tracking-[0.2em] text-muted">
            {t("starters.newSession")}
          </div>
          <h2 className="mt-2.5 font-serif text-[26px] leading-tight text-text">
            {t("starters.heading")}
          </h2>
          <p className="mt-2 text-sm leading-relaxed text-muted">
            {showCards ? t("starters.subheading") : t("starters.subheadingNoCards")}
          </p>
        </div>

        {showCards && (

        <div className="mt-7 overflow-hidden rounded-card border border-border bg-surface shadow-card">
          {WORKFLOW_STARTERS.map((s) => (
            <button
              key={s.id}
              onClick={() => {
                void (async () => {
                  try {
                    await s.prepare?.();
                  } catch (e) {
                    toast.error(
                      t("starters.error.setup", {
                        message: e instanceof Error ? e.message : String(e),
                      }),
                    );
                    return;
                  }
                  if (s.command) onPick(s.prompt, s.command);
                  else onPick(s.prompt);
                })();
              }}
              className="group flex w-full items-center gap-3.5 border-t border-border px-4 py-3.5 text-left transition-colors first:border-t-0 hover:bg-surface-2"
            >
              <span className="grid h-9 w-9 shrink-0 place-items-center rounded-full bg-surface-2 text-accent ring-1 ring-border transition-colors group-hover:bg-surface">
                {s.icon}
              </span>
              <span className="min-w-0 flex-1">
                <span className="block text-[13.5px] font-medium text-text">
                  {starterCopy[s.id]?.title}
                </span>
                <span className="mt-0.5 block text-xs leading-snug text-muted">
                  {starterCopy[s.id]?.description}
                </span>
              </span>
              <ChevronRight
                size={16}
                className="shrink-0 text-muted/60 transition-transform duration-200 group-hover:translate-x-0.5 group-hover:text-muted"
              />
            </button>
          ))}
        </div>
        )}
      </div>
    </div>
  );
}
