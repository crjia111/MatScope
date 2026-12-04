---
name: paper-analysis
description: Download, extract and read specified scientific papers, locate source passages and optionally analyze accessible evidence with a configured compatible model.
metadata:
  version: "2.1"
---

# Paper reading and evidence

Use download-paper with a public URL or `--doi` to look up an open copy. Extract-text accepts local papers or a catalog and writes text plus papers.json. For downloaded PDFs and article XML, pass `--expected-doi` and `--expected-title` when available to check paper identity. Require full text with --require-fulltext when needed. Batch text paths are the returned content_file values.

read-segment takes input, start and length and returns next_start; find-in-text takes input and term and returns literal offsets. Offsets count Unicode characters. These local operations do not need a remote chat service. analyze-paper optionally uses the configured compatible service; otherwise the current agent reads the extracted evidence directly.

Keep abstract, excerpt and full-text evidence distinct. Check truncation and per-paper failures. For preparation parameters, preserve the actual passage, paper ID, URL, content_file and offsets; do not infer numerical methods from an abstract.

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
