---
name: materials-search
description: Discover existing material structures from required elements or query exact formulas in COD, OQMD, AFLOW and Materials Project, preserving source records and CIF provenance.
metadata:
  version: "2.1"
---

# Materials discovery

Use `discover-materials --elements <names-or-symbols> --limit 30` for an element-driven request. Every required element must occur; additional elements are allowed. Use `--exclude-elements` for explicit exclusions. The adapter uses configured Materials Project element queries. Public exact-query adapters can instead use `--formulas <cited-formulas> --sources cod oqmd aflow`. Literature supplies those formulas; do not invent a source record. Unsupported element querying, service errors and zero hits are distinct outcomes.

`search-materials --formula <formula>` retains exact lookup. `recommend-materials` ranks existing fields within each source; this is not thermal-target ranking. Use thermal-screening for actual conductivity results. Preserve different phases, and deduplicate equivalent structures while keeping all source IDs.

The operation writes materials.json and actual CIFs. Discovery records include stable candidate IDs, element constraints, source metadata, original structure hashes and separate experimental/synthesis evidence fields. Database presence alone does not establish synthesis or measurement. Resolve legacy CIF references relative to their materials.json file.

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
