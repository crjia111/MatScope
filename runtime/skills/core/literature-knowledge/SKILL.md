---
name: literature-knowledge
description: Build and query a persistent semantic index of a selected paper collection with source IDs and Unicode character offsets.
metadata:
  version: "2.1"
---

# Literature evidence index

Use index-papers with papers.json, index-dir, collection and chunk-size. Query with search-knowledge using the same index, collection, embedding model and chunk size. Index and result paths must stay in workspace results. Pass the returned index path explicitly to subsequent queries.

Google embeddings require a configured GOOGLE_API_KEY service; the current adapter sends text remotely and does not load a local embedding model. Missing embedding access must not block ordinary paper reading or thermal research. Retrieved distance is a relevance ordering, not evidence strength. Recheck source context and access level before citing a chunk. Use one index writer at a time.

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
