---
name: thermal-screening
description: Check and rank existing or generated crystal candidates against a 300 K lattice thermal conductivity target, using traceable convergence and prediction artifacts. Also maintains the primary agent's research checkpoints.
metadata:
  version: "1.0"
---

# Thermal target screening

Read the candidate manifest and use `run_science_skill` with this skill's ID.
`check-results` verifies evidence without ranking; `rank-candidates` also writes
`screening.json` and `comparison.csv`. Both take `--manifest <workspace-path>`.
Use `doctor` before execution. These operations use only the Python standard
library; they do not install dependencies, run simulations or call a model.
Resolve helper paths from the discovered skill, not a presumed `.agents` folder.

## Candidate manifest

Use `schema_version: 1`, normalized `required_elements`, optional
`excluded_elements`, `temperature_K: 300`, `property: lattice_thermal_conductivity`,
and `target` as either `{"kind":"point","value":5}` or
`{"kind":"range","min":3,"max":5}`. `recommendation_limit` defaults to 3.

Each `candidates` entry needs:

- A stable `candidate_id`, `formula`, `elements`, `structure_version` and
  `origin_type` (`database` or `generated`).
- `structure` with workspace-relative `path` and `sha256` for the original CIF.
- Database `origins`, or the generator's actual `generation` record.
- `relaxation` pointing to `relaxation.json` and `prediction` pointing to
  `thermal_conductivity.json`; use `{path,sha256}` references where available.
- Separate `experimental_structure_record`, `synthesis_evidence` and
  `measurement_evidence`. Unknown is not evidence. Preserve generated structures'
  `novelty_status: unverified` until a documented novelty investigation says more.

The checker requires converged relaxation, matching original and relaxed input
hashes, positive finite values, recorded model hashes and a Kappa-P result.
Keep rejected or missing results in `unresolved`; do not fabricate replacement
values or remove a failed candidate's record.
If the primary shortlist contains no generated candidate, the best usable
generated result is returned separately in `generated_alternatives`. It remains
exploratory and may be outside the target range; include a conditional preparation
proposal without labeling it as a target hit.

For schema version 2 element-driven research, the data review proposes formulas
from evidence rather than selecting from the known database formulas. Each
proposal needs a rationale and source-linked evidence. The host normalizes the
reduced formula and queries every configured database; any hit, invalid element
set, or incomplete query excludes that formula from generation. A complete
no-match check is recorded as `formula_novelty_status: novel_to_database`.
Explicit user formulas are exempt and use `formula_novelty_status:
user_specified`; they are never described as new formulas. At least one generated
structure must pass validation before formal candidate screening can proceed.

## Recommendation semantics

Rank by Kappa-P target distance. Report Kappa-MTP separately; do not average the
methods or turn their difference into a confidence interval. Range targets use
distance to the nearest boundary; point targets use absolute and relative
deviation. A point target without user tolerance means nearest predictions, not
verified target satisfaction. If a range has no hits, label the shortlist as
out-of-range alternatives. Tie-break by available synthesis evidence, then ID.
These checks establish recorded consistency for model screening, not novelty,
thermodynamic stability, successful preparation or measured performance.

## Primary-only checkpoints

Use `init-workflow --workflow results/research/<id>/workflow.json --brief <brief.json>`
to create a versioned checkpoint. The brief contains the target fields above and
`workflow_id`. Repeating the same brief preserves the existing workflow.

Use `update-task --workflow <path> --input <task.json>` with `task_id`, `agent`,
`status`, `inputs`, `artifacts`, and optional actual execution-file `jobs` paths.
Valid states: pending, running, complete, partial, blocked, failed, skipped.
The primary alone writes checkpoints; specialists return their own handoffs.
Completed tasks require real artifacts. `inspect-workflow --workflow <path>`
checks artifact hashes. Query running jobs with `run_science_skill status` before
resuming; never submit a duplicate live calculation. Changed evidence invalidates
dependent work. A stale checkpoint lock requires inspection, not blind deletion.
Dependency signatures are recorded when a task starts or completes. Inspect
both artifact_problems and dependency_problems: an upstream edit, rerun or stale
ancestor invalidates downstream reuse even if its own report files still exist.
Recheck legacy dependent tasks without recorded signatures before reuse.
