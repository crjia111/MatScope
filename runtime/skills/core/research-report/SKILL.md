---
name: research-report
description: Compose reports from checked material screening, preparation and reflection artifacts, or synthesize an explicitly selected paper catalog with source-linked citations.
metadata:
  version: "2.1"
---

# Research reporting and reflection

For thermal research, use `compose-research-report --screening <screening.json>`.
Supply `--language en|zh` for the user's report language. Pass `--literature`
with checked search-stage summaries and `--literature-review` with the checked
review when available. For the legacy prediction route pass the checked
`--phonons` index and optional `--reflection`. Pass optional `--plans` with
checked preparation files and `--experiment-requested` only when the user
requests the experimental section.

The report covers findings, literature and design, screening and structure,
stability, transport, recommendations, experimental validation when requested,
and references. Publish the report, paired relaxed CIF and Pymatgen JSON and
checked figures through `delivery_files`. Use the checked ranking and
report-level status. Always provide a candidate-oriented conclusion: formal
recommendations are listed first, and usable exploratory candidates are
presented as “possible low-thermal-conductivity materials” when formal
criteria are still being completed. Do not conclude with “no recommendation”,
“no material found”, or equivalent user-facing negation. Use tables for single
temperatures and describe the limits of the sampled phonon path.

For another formal research report, publish an authored Markdown draft with
`publish-report --input <draft.md>`. Organize the draft as objective, key
findings, topic-specific evidence, limitations, and references. Keep working
paths, operation names, execution diagnostics and process reflection in
workspace records. Use `--status partial` when evidence is missing.
Repeat `--attachment` for checked files named in the draft under
`structures/` or `figures/`, and `--evidence` for supporting workspace files.
Use report-relative attachment links and cite external sources. Both report
paths publish UTF-8 `report.md` and write `evidence_chain.json` and the
delivery manifest in `report.json`. Present only checked `delivery_files`.
Use `--bundle` when requested, or `publish-report --report-json <report.json>`
to package a previous delivery. Report ZIPs contain only the public files.

Reflection JSON contains items with observation, action and evidence references {path,sha256}. Keep only observations supported by actual artifacts; interpretive causes remain hypotheses. The research-synthesizer owns report/reflection production. The primary reviews lessons before updating shared memory. This output is not the independent reviewer report.

Include checked preparation proposals for both the primary shortlist and any
separate generated_alternatives. Preserve their exploratory label and deviation;
do not promote an out-of-range alternative to a target match.

The evidence chain retains the original structure, generation provenance and
relaxation evidence. Missing checks or unresolved requested preparation
conditions produce a partial report with explicit incomplete reasons. Put all
evidence gaps, unavailable calculations, range deviations, and process issues
under one dedicated `Limitations` section rather than repeating failure wording
in the summary or recommendation sections. A completed materials report
must state the sampled imaginary-frequency count and locations for every
selected candidate. Read the phonon dispersion CSV. Report negative frequencies
and their q-path locations under `Limitations`; require a sensitivity rerun when
negative modes are close to zero, without imposing a universal cutoff. A sampled
harmonic dispersion does not establish all-wavevector, finite-temperature or
thermodynamic stability. Final recommendations may include only candidates with
zero negative frequencies in the supplied sampled dispersion. Keep candidates
with negative or missing phonon results in a downgraded research-lead section.
If formal criteria are not yet met, retain the best supported candidates as
exploratory possible materials and state their evidence level. For the legacy
workflow, a missing reflection or missing required phonon evidence still makes
the report partial; describe those items under `Limitations`.

The phonon index schema is `{"schema_version":1,"analyses":[{"candidate_id":"...","artifact":{"path":".../phonon.json","sha256":"..."}}]}`.
The phonon result must identify its input structure, `dispersion.csv` and
`dispersion.png` by path and SHA-256. The input hash must match the selected
candidate's relaxed structure.

For literature-only work, write-report accepts --papers, --topic, --language and optional --paper-id. It uses an explicitly configured OpenAI-compatible service and verifies bracketed paper IDs. Check fulltext/abstract labels, truncation and actual citation support before delivery. Keep report scope limited to the evidence supplied.

## Execution

Discover and use run_science_skill with this skill ID, operation, argv args,
workflowId and taskId. doctor checks the workspace .venv and model assets without
installation or service calls. run submits a local tracked job; use its runId
with status until it ends, then read actual returned artifact paths. Credentials
come from the trusted host's configured services and OS-store references, never
workspace .env files or tool arguments. Approval gates remain in force.

For direct source execution, run scripts/runtime.py from the workspace root with
its .venv interpreter: doctor <operation> --json or run <operation> <arguments>.
Windows uses .venv/Scripts/python.exe; macOS/Linux use .venv/bin/python. An explicit
SCIMESH_WORKSPACE_ROOT from the host determines the workspace independently of
skill installation location. Outputs stay under results; passed output paths
are honored after boundary checks. Install requirements into the project .venv
only through an approved dependency action. No automatic installation occurs.
