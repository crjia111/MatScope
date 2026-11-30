---
name: workflow-composer
description: Compose, validate, save, and run MatScope hybrid workflows combining deterministic nodes (code, tool, http, template, if_else, loop, human_gate, subworkflow) with AI nodes (llm, agent). Use whenever designing, assembling, or automating multi-step workflows.
---

# MatScope Workflow Composer

Use this skill to assemble durable, verifiable hybrid workflows in MatScope without turning every step into an expensive autonomous agent session.

## Core Assembly Principles

1. **Discover real capabilities first**: Always call `workflow_list_capabilities` before drafting a workflow so every `expertId`, `serverId`/`toolName`, and `skill` matches what is installed and allowed in the active workspace.
2. **Deterministic before Agentic**:
   - Use `tool` for MCP server calls or built-in workspace reads (`matscope/list_files`, `matscope/read_text_file`).
   - Use `http` for external REST APIs and `template` (`json_extract` / `jinja` / `join`) for formatting, aggregation, and field mapping.
   - Use `code` (`python`, `r`, `shell`) for data cleaning, statistics, parsing, and plotting.
   - Use `if_else` for deterministic quality gates or routing, and `loop` (`for_each` / `while`, max 20 iterations) for batch processing.
   - Use `human_gate` before high-impact decisions or when human input/review is required.
   - Reserve `llm` for single-turn structured classification/summarization and `agent` for open-ended multi-step research.
3. **Wire data explicitly**:
   - Pass lightweight structured values via `{{#nodes.<id>.outputs.<path>#}}` or `{{#inputs.<key>#}}`.
   - Pass large files and verifiable deliverables via `outputContract.artifacts` and `inputs` (workspace-relative paths only).
4. **Validate & iterate incrementally**:
   - Run `scripts/validate_workflow.py` locally or call `workflow_validate` to catch cycles, missing branch targets, or invalid ancestor references.
   - Use `workflow_patch_node` to modify or remove single nodes without rewriting the whole graph.
   - Use `onError: "continue"` + `retryPolicy` (`maxRetries`, `backoffMs`) on external HTTP/MCP steps that should route failures cleanly through `if_else`.
   - Call `workflow_save` to store in the project library, `workflow_run` to start execution, and `workflow_control` (`pause`/`resume`/`retry`) to recover non-approval issues. When `workflow_run` returns `awaitingApproval: true`, ask the user to confirm in Workflows UI before inspecting again.

## References

- Node schemas & variable syntax: `references/node-schemas.md`
- Common hybrid workflow patterns: `references/patterns.md`
- Offline validator: `scripts/validate_workflow.py`
