---
name: literature-search
description: Find papers by topic, author or arXiv ID; import, select and export a source-linked paper catalog for scientific evidence discovery.
metadata:
  version: "2.1"
---

# Literature discovery and catalogs

Use search-papers with query, sources and limit, or search-by-author with an author. Available adapters are arXiv, Semantic Scholar and configured Tavily, plus Crossref and DataCite for DOI-linked literature discovery without an API key. Tavily web/news results remain web evidence. Preserve stable IDs, queries, access limits and source failures. Do not infer full-text methods from metadata.

Use `--offset` with Crossref alone for bounded follow-up pages. For materials, search formula, chemical name, and sourced mineral or structure-family terms as separate queries. A related-material hit needs composition and phase verification before use as evidence for the target material.

Use plan-search only when an OpenAI-compatible service is configured. Catalog selection, import, filtering and CSV operations can use existing local files. Pass actual returned papers.json paths to later tasks. Full-text reading belongs to paper-analysis. For thermal research, collect reported materials, composition/phase, 300 K conductivity definition and preparation sources; distinguish total and lattice conductivity.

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
