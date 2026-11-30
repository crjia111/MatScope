---
name: synthesis-planning
description: Prepare and check evidence-linked synthesis and validation proposals for existing or generated materials, distinguishing direct published routes, analogous routes and hypotheses. Used by the experiment-planner specialist.
metadata:
  version: "1.0"
---

# Preparation and validation proposals

Use this skill as `experiment-planner`. Consume the shortlist, its actual
structures and calculations, and the literature specialist's evidence. Ask the
primary for gaps; do not delegate or restart broad searches. An unfamiliar
generated structure requires a conditional preparation proposal, not a claim
that it has been synthesized or that its novelty has been established.

For each candidate, state precursors, steps, equipment, process variables,
phase-identification measurements, lattice-conductivity validation, decision
criteria, and unresolved facility or sample constraints. Keep published values
separate from analogous conditions and proposed screening ranges. Distinguish
total measured conductivity from lattice conductivity, and address temperature,
porosity, grain boundaries, orientation and electronic contributions where relevant.
Do not invent a repeat count or claim it establishes statistical power.

## Structured plan

Write `schema_version: 1`, `candidate_id`, `origin_type` (database/generated),
`route_basis` (published/analogue/hypothesis), `precursors`, `steps`, `parameters`,
`equipment`, `verification`, `decision_criteria` and `limitations`.

Each parameter contains `name`, `value`, `unit`, and `basis`:

- `published`: direct evidence for this exact candidate, with `evidence_id`.
- `analogue`: actual published conditions for another material, with
  `evidence_id`; adaptation to the candidate remains proposed.
- `proposed`: an explicitly proposed condition with a `rationale`.
- `unresolved`: a missing parameter, without an invented value.

A generated candidate's route is analogue or hypothesis until candidate-specific
experimental evidence is established. Do not describe analogous preparation as
a direct published route for the generated structure.

## Evidence and checks

Use a `schema_version: 1` evidence document with a `sources` array. Each located
passage records `evidence_id`, `paper_id`, `url`, `access`, workspace-relative
`content_file`, Unicode-character `start` and `end`, and optional exact `quote`.
Direct evidence also records its `candidate_id`. Parameters retain their source
value and source unit so they can be located in the actual passage. Abstracts
can support broad context, but not detailed published process parameters.

Use `run_science_skill` with `check-plan --plan <plan.json> --evidence <evidence.json>`.
It writes `checked-plan.json` with the plan, checks and unresolved conditions.
Do not send a failed check to the reporting agent as an accepted plan; correct
the source linkage or downgrade the unsupported parameter to unresolved.
`draft-template --candidate-id <id> --origin database|generated` creates an
explicitly incomplete template when needed. These helpers use only stdlib.

Return the checked artifact, located sources, conditions and remaining gaps.
The checker verifies recorded values and locations, not chemical feasibility
or facility safety; all procedures remain proposals for human implementation.
