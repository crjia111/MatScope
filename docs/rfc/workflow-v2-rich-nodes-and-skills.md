# MatScope Workflow v2 Development Plan: Rich Nodes, Non-Agent Hybrid Orchestration, and Skills-Driven Assembly

> **Document version**: `v2.0.0-draft`
> **Date**: 2026-11-28
> **Code baseline**: MatScope `0214570` (`SCHEMA_VERSION = 1`, OpenCode `2.2.5`, dual-engine `LangGraph` / `EvoFlow`)
> **Reference open-source projects**: Dify (`GraphEngine` / `VariablePool`), n8n (node categories and `n8n-io/skills`), Windmill (multilingual script nodes), Sim Studio (deterministic logic + HITL approvals), Orbflow (CEL expression routing), and `agentskills.io` (progressive disclosure specification)

---

## 0. Objectives and Code Review Findings

### 0.1 Core Objectives
1. **Break the constraint that every node must be an Agent**: While preserving MatScope's workspace isolation, approval gating, SHA-256 artifact receipts (`ArtifactReceipt`), and recoverable run state, introduce lightweight LLM, deterministic scripting, direct MCP tool invocation, HTTP requests, template transformations, conditional routing, bounded loops, and human-gate nodes.
2. **Maintain both structured state and the file contract**: Add node-level structured outputs (`outputs`) and a variable-reference pool alongside the existing `ArtifactInput` / `Handoff` file evidence chain, eliminating the overhead of writing a file merely to pass a single field.
3. **Skills-driven automatic workflow assembly**: Use `SKILL.md` progressive disclosure instead of a bloated global system prompt, enabling the Agent to automatically compose, validate, save, and run hybrid workflows from actual runtime capabilities (Experts + MCP Tools + Skills + deterministic nodes).

### 0.2 Constraints and Pitfalls Identified by the Preliminary Code Review
A module-by-module review preceding this plan identified six architectural constraints that the implementation must address:

1. **Decouple the SQLite storage version from the definition schema version**
   * **Current state**: [store.rs](file:///D:/CodingProject/open-science/crates/osd-core/src/workflow/store.rs#L151-L175) directly verifies `workflow_meta.schema_version == types::SCHEMA_VERSION` (currently `1`) when opening `.openscience/workflows.db`; any mismatch prevents the database from opening and returns an error.
   * **Action**: Introduce two independent constants, `STORE_SCHEMA_VERSION` (the SQLite schema version, retained at `1` or migrated idempotently) and `DEFINITION_SCHEMA_VERSION` (the workflow definition protocol version, supporting `1 | 2`), so that an upgrade cannot make existing project workflow databases inaccessible.
2. **State convergence and join deadlocks under conditional branches**
   * **Current state**: `derive_status` in [mod.rs](file:///D:/CodingProject/open-science/crates/osd-core/src/workflow/mod.rs#L1353-L1380) requires every node to be `NodeStatus::Complete` before the run can be considered successful; [run_join](file:///D:/CodingProject/open-science/crates/osd-core/src/workflow/mod.rs#L1216-L1294) requires every `dependencies()` entry to be `Complete`.
   * **Action**: Add `NodeStatus::Skipped`; `derive_status` treats `Complete | Skipped` as successful terminal states. Add `join_mode: JoinMode` to `TemplateKind::Join` (`All` for parallel fan-in and `AnySettled` for conditional convergence, ignoring inactive `Skipped` upstream nodes to avoid deadlocks in conditional diamonds).
3. **Host-native approval loop for non-Agent nodes**
   * **Current state**: [workflow_runtime.rs](file:///D:/CodingProject/open-science/crates/osd-core/src/workflow_runtime.rs#L728-L753) detects approvals only by polling OpenCode's `/api/permission/request`.
   * **Action**: Non-Agent nodes (`code` / `http` / `tool` / `human_gate`) must not create an OpenCode session. `WorkflowHost` must directly generate host-level approval requests in `Attempt.pending_approval` and expose a unified approval-response interface that reuses the existing `AwaitingApproval` UI and security defaults (**never bypass manual approval**).
4. **DAG topology constraints for both scheduling engines**
   * **Current state**: Both [langgraph_bridge.py](file:///D:/CodingProject/open-science/runtime/workflow/langgraph_bridge.py#L141-L166) and [evoflow_bridge.py](file:///D:/CodingProject/open-science/runtime/workflow/evoflow_bridge.py#L234-L246) validate external graphs as acyclic DAGs.
   * **Action**: Encapsulate loop/batch nodes (`loop`) as internal subgraphs or iteration bodies. Each remains one DAG node in the external graph, with a hard `maxIterations` bound internally, supporting both engines without modifying EvoFlow's pinned external source ([evoflow-source-manifest.json](file:///D:/CodingProject/open-science/runtime/workflow/evoflow-source-manifest.json)).
5. **Compatibility between `deny_unknown_fields` and historical data**
   * **Current state**: [types.rs](file:///D:/CodingProject/open-science/crates/osd-core/src/workflow/types.rs#L5-L80) uses `#[serde(deny_unknown_fields)]` extensively, while [library.rs](file:///D:/CodingProject/open-science/crates/osd-core/src/workflow/library.rs) and exports serialize `Definition` / `Snapshot` directly.
   * **Action**: Use `#[serde(untagged)]` or a versioned entry point (`DefinitionV1` / `DefinitionV2`) to retain lossless deserialization of `v1` JSON, while preserving strict validation of version-specific `v2` fields.
6. **Gateway Web and mobile viewport compatibility**
   * **Current state**: Project standards require all features to support desktop, Gateway Web, and narrow mobile viewports (390px). Only the Owner may manage workflows ([WorkflowsPage.tsx](file:///D:/CodingProject/open-science/apps/desktop/src/app/routes/WorkflowsPage.tsx#L72)).
   * **Action**: Canvas node cards, property forms, the `human_gate` review panel, and run-state `outputs` viewers must retain the responsive, collapsible three-column layout and must not depend on local-desktop-only file dialogs.

---

## 1. Module Overview

The implementation consists of **8 clearly bounded modules**:

| Module | Name | Responsibilities | Main paths |
| :--- | :--- | :--- | :--- |
| **M1** | Protocol, schema, and storage | `v2` node definitions, structured outputs, static validation, and database/library compatibility | `crates/osd-core/src/workflow/{types,validation,store,library}.rs` |
| **M2** | Variable pool and expression evaluator | `{{#...#}}` variable resolution, template rendering, and safe condition evaluation | `crates/osd-core/src/workflow/expr.rs` (new), `Cargo.toml` |
| **M3** | Hybrid node executors and host approvals | Separate `NativeExecutor` and `DeterministicExecutor`; host-native approvals | `crates/osd-core/src/workflow_runtime.rs`, `crates/osd-core/src/workflow/mod.rs` |
| **M4** | Dual scheduler integration | `LangGraph` / `EvoFlow` support for new node types and conditional skips | `runtime/workflow/{langgraph_bridge,evoflow_bridge}.py`, `engine.rs` |
| **M5** | TypeScript SDK and communication layer | Strong frontend contracts, `v1/v2` parsing, capability discovery, and human-gate APIs | `packages/sdk/src/workflow.ts`, `apps/desktop/src/lib/workflow.ts` |
| **M6** | Skills-driven assembly and generation | `workflow-composer` skill, upgraded plugin tools, and `experiment-planner` alignment | `runtime/skills/core/workflow-composer/`, `runtime/osd-plugin/workflow.ts`, `workflow_generation.rs` |
| **M7** | Visual canvas and studio UI | Rich-node palette, multi-branch canvas, property forms, `human_gate`, and hybrid templates | `apps/desktop/src/components/workflow/`, `WorkflowsPage.tsx`, `workflowTemplates.ts` |
| **M8** | Quality gates, security audit, and release | Rust/Python/TypeScript unit and integration tests, security baseline validation, and phased acceptance gates | `crates/osd-core/src/workflow/tests.rs`, `apps/desktop/src/test/` |

---

## 2. Detailed Module Plans

### Module 1 (M1): Protocol, Schema, and Storage

#### 1.1 Node Types (`WorkflowNode` v2)
Retain existing `agent` and `template` semantics and extend the system to **4 categories and 10 node types**:

| Category | `kind` | Purpose | Core configuration |
| :--- | :--- | :--- | :--- |
| **AI reasoning** | `agent` | Bind an OpenCode Subagent for open-ended, multi-step research and tool use | `expertId`, `goal`, `model`, `skills?`, `viewpoint`, `inputs`, `outputContract` |
| **AI reasoning** | `llm` | Single-turn lightweight inference, classification, or structured extraction without a full interactive session | `model`, `systemPrompt`, `userPrompt` (variables supported), `responseSchema?`, `temperature?` |
| **Deterministic** | `code` | Run deterministic Python / R / Shell scripts in a controlled environment | `language` (`python` \| `r` \| `shell`), `script` or `scriptPath`, `args`, `outputArtifacts`, `timeoutSec` |
| **Deterministic** | `tool` | Invoke a configured MCP tool or built-in host tool directly, without LLM inference | `serverId`, `toolName`, `arguments` (variable templates supported), `outputArtifacts` |
| **Deterministic** | `http` | Call an external REST/HTTP API declaratively | `method`, `url`, `headers`, `query`, `body`, `timeoutSec`, `extractJsonPath?` |
| **Data transformations** | `template` | Inline host-side text aggregation, Jinja rendering, and JSON extraction/mapping | `template` (`join` \| `jinja` \| `json_extract`), `joinMode?` (`all` \| `any_settled`), `expression` |
| **Control flow** | `if_else` | Multi-branch routing based on expressions | `branches: Array<{ id, label, condition }>` + `defaultBranchId` |
| **Control flow** | `loop` | Concurrent `map` over an array or bounded `while` self-correction | `mode` (`for_each` \| `while`), `itemsExpr?`, `conditionExpr?`, `maxIterations` (hard limit `<= 20`), `bodyNodes` |
| **Human collaboration** | `human_gate` | Pause execution for a person to review artifacts or provide structured parameters | `prompt`, `reviewArtifacts`, `formFields?: Array<{ key, label, type, required }>` |
| **Reuse** | `subworkflow` | Dynamically reference and execute a saved library `SavedWorkflow` | `workflowId`, `scope`, `inputMapping` |

#### 1.2 Data Model and State Extensions
* **Version definitions**:
  * In `types.rs`, define `pub const STORE_SCHEMA_VERSION: u32 = 1;` and `pub const DEFINITION_SCHEMA_VERSION: u32 = 2;` (`validation.rs` accepts `schema_version == 1 || schema_version == 2`).
* **Workflow input and environment declarations**:
  * Add optional `inputs_schema: Vec<WorkflowInputField>` (run parameters, analogous to Dify `start` variables) and `edges_meta` (optional branch-label mappings compatible with the existing `dependsOn` array topology) to `Definition`.
* **Conditional edges and node states**:
  * Retain `depends_on: Vec<String>` on each `WorkflowNode` and add `when: Option<BranchCondition>`, such as `{ source_node: "check_1", branch_id: "pass" }`, preserving existing topology while supporting precise branch activation.
  * Add `NodeStatus::Skipped`; `NodeStatus::terminal()` returns `true` for this state.
* **Structured outputs**:
  * Add `#[serde(default)] pub outputs: Option<serde_json::Value>` and `#[serde(default)] pub selected_branch: Option<String>` to `Attempt`, exposing small JSON results to the variable pool. Default structured output limit is 256 KB per node; larger values must be written to workspace files and passed through `artifacts`.
* **Host-native approvals and human form responses**:
  * Extend `PendingApproval` with `kind: ApprovalKind` (`Permission` \| `HumanGate`) and optional `form_fields`. Add `SubmitGate { node_id: String, approved: bool, payload: serde_json::Value }` to `ControlCommand`.

#### 1.3 Validation Upgrades (`validation.rs`)
* Apply `relative_path` checks to `code.script_path`, `code.output_artifacts`, `tool.output_artifacts`, and `human_gate.review_artifacts`.
* Statically validate variable syntax: scan `{{#nodeId...#}}` references and require `nodeId` to be an ancestor of the current graph node, or in the `inputs` / `loop` context, preventing future or nonexistent node references.
* Require at least one conditional branch and one `defaultBranchId` for `if_else`; every downstream `when.branch_id` must be a valid branch ID of the corresponding `if_else` node.
* Enforce loop limits: `max_iterations` is `1..=20`, nested `loop` nodes are forbidden in `bodyNodes`, and all nodes count toward `limits.max_nodes` to prevent combinatorial explosion.
* Validate `subworkflow` references: forbid self-reference and nesting deeper than three levels.

---

### Module 2 (M2): Variable Pool and Expression Evaluation

#### 2.1 Variable Addressing
Use Dify-like double-brace syntax to avoid conflicts with ordinary single-brace JSON, implemented in the new `crates/osd-core/src/workflow/expr.rs`:
* `{{#inputs.<key>#}}`: workflow run parameters.
* `{{#nodes.<node_id>.outputs.<json_path>#}}`: structured JSON output from any upstream node.
* `{{#nodes.<node_id>.handoff.summary#}}`: summary text from an upstream `agent` or `join` node.
* `{{#nodes.<node_id>.artifacts[0].path#}}`: validated artifact path from an upstream node.
* `{{#loop.item#}}` / `{{#loop.index#}}`: available only inside a `loop` subgraph.

#### 2.2 Template Rendering and Expression Evaluation
* **Template rendering (`minijinja`)**:
  * Add `minijinja` (lightweight, pure Rust, no external runtime) to [Cargo.toml](file:///D:/CodingProject/open-science/crates/osd-core/Cargo.toml).
  * Preprocess `{{#...#}}` or bind the context (`inputs`, `nodes`, and `loop`) through custom delimiters, then render `llm.userPrompt`, `http.url/body`, `tool.arguments`, and `template(jinja)` with type-safe values.
  * **Injection constraints**: For `tool.arguments` or JSON-form `http.body`, use structured-value substitution to preserve number/boolean/array types. Serialize to text only for string concatenation, preventing malformed JSON.
* **Condition evaluation (`cel-interpreter` or a restricted comparator)**:
  * Evaluate `if_else` branches and `loop(while)` exit conditions such as `nodes.audit.outputs.row_count > 100 && nodes.audit.outputs.missing_rate < 0.05`.
  * Strictly disable filesystem, network, and reflection functions. Bound evaluation steps and string length (`<= 4096` bytes).

---

### Module 3 (M3): Hybrid Node Executors and Host Approvals

#### 3.1 Executor Separation
Split execution in [mod.rs](file:///D:/CodingProject/open-science/crates/osd-core/src/workflow/mod.rs) and [workflow_runtime.rs](file:///D:/CodingProject/open-science/crates/osd-core/src/workflow_runtime.rs) into two pathways. `WorkflowHost` manages `Attempt` lifecycle, replay-safe generation fencing, and `ArtifactReceipt` validation for both:

1. **Inline host execution (millisecond latency, no child process)**
   * `template` (`join` / `jinja` / `json_extract`): Read validated upstream `outputs` / `handoff` directly from `Snapshot`, write the result to `Attempt.outputs` and `Attempt.handoff`, and mark the node `Complete`.
   * `if_else`: Evaluate the variable pool and write `Attempt.selected_branch` and `outputs = { "branch": "<id>" }`; the host marks direct downstream nodes of the other branches `NodeStatus::Skipped`.
2. **Asynchronous non-Agent execution (`DeterministicExecutor`)**
   * **`code` nodes**:
     * **Default approval gate**: Scripts not explicitly preauthorized by workspace security policy enter `NodeStatus::AwaitingApproval`, displaying the language, source script, and target output paths.
     * **Execution**: Reuse or derive a single-run isolated executor from [kernel_bridge.py](file:///D:/CodingProject/open-science/runtime/kernel/kernel_bridge.py) / the `kernel_bridge.R` protocol for Python and R. Lock the working directory to the current `workspace`, inject read-only `SCIMESH_INPUTS_JSON` and the output return file `SCIMESH_OUTPUT_JSON`, and do not inherit credential environment variables. After execution, the host checks declared `outputArtifacts` and creates SHA-256 `ArtifactReceipt` records.
   * **`tool` nodes**:
     * Invoked through the host's internal MCP channel. Apply field minimization and security boundaries similar to [browser_mcp_proxy.rs](file:///D:/CodingProject/open-science/crates/osd-core/src/browser_mcp_proxy.rs). Writes and external calls trigger host `PendingApproval`; JSON responses are written to `Attempt.outputs`.
   * **`http` nodes**:
     * Executed by Rust `reqwest` using system proxy support (`system_proxy.rs`) and timeout controls. By default, deny loopback, private-network, and metadata addresses to protect against SSRF, unless the user explicitly allows a local service. Host-inject secret references in headers from the OS keychain, and **never write decrypted credentials into `Snapshot`, `Event`, or `workflow-runtime.jsonl`**.
   * **`llm` nodes**:
     * Call OpenCode through `NativeExecutor` with a minimal no-tools system role, one-turn prompt, and structured JSON output parsing. Enforce model policy validation ([model_settings.rs](file:///D:/CodingProject/open-science/crates/osd-core/src/model_settings.rs)) and record token/cost observations (`record_observations`).
3. **Human and compound nodes**
   * **`human_gate`**: Enter `AwaitingApproval` (`ApprovalKind::HumanGate`). On approval/form submission or rejection through `ControlCommand::SubmitGate`, store form data in `Attempt.outputs`; approval yields `Complete`, while rejection yields `Blocked`/`Failed`.
   * **`loop` / `subworkflow`**: `WorkflowHost` maintains the internal child-execution state machine, reusing the main workflow's `Attempt` persistence and recovery semantics. After a crash or restart, execution enters `RecoveryRequired`; nodes with side effects are never replayed automatically.

#### 3.2 Host-Native Approval API Extension
* Add the `"replyApproval"` operation to `workflow_runtime.rs::api` (accepting `runId`, `nodeId`, `requestId`, `approved`, and `payload?`), enabling desktop and Owner Gateway Web to handle deterministic-node approvals and `human_gate` submissions uniformly without requiring OpenCode's `/api/permission/request`.

---

### Module 4 (M4): Dual Scheduling Engine Integration

#### 4.1 Scheduler Contract Upgrades (`engine.rs`, `langgraph_bridge.py`, `evoflow_bridge.py`)
* **Synchronized node validation**:
  * Support all `v2` node types in `langgraph_bridge.py` ([build_compiled_definition_graph](file:///D:/CodingProject/open-science/runtime/workflow/langgraph_bridge.py#L109-L188)) and `evoflow_bridge.py` ([sdk_definition](file:///D:/CodingProject/open-science/runtime/workflow/evoflow_bridge.py#L135-L165)).
  * In `evoflow_bridge.py`, map non-`agent` nodes consistently to `executor="template"` or managed native adapter steps, retaining unmodified `evoflow-harness` source and valid SHA-256 source-manifest checks.
* **Conditional `Skipped` propagation**:
  * Add `#[serde(default)] pub skipped: Vec<String>` to `Decision` ([types.rs](file:///D:/CodingProject/open-science/crates/osd-core/src/workflow/types.rs#L446-L452)).
  * Implement one set of rules in scheduler decision functions such as `evaluate_scheduler_step`:
    1. If a node's `when` specifies `source_node` and `branch_id`, its state becomes `skipped` when `source_node` is `Complete` but its `selected_branch != branch_id`.
    2. If any upstream of an ordinary node (not an `any_settled` join) is `Skipped`, the node is cascaded to `skipped`.
    3. For `join(joinMode: "any_settled")`, the node becomes ready when every upstream is terminal (`Complete | Skipped`) and at least one is `Complete`. If all upstream nodes are `Skipped`, the join itself is also `Skipped`.

---

### Module 5 (M5): TypeScript SDK and Communication Layer

* **Update [packages/sdk/src/workflow.ts](file:///D:/CodingProject/open-science/packages/sdk/src/workflow.ts)**:
  * Extend the `WorkflowNode` union and `WorkflowNodeStatus` with `"skipped"`.
  * Support `schemaVersion: 1 | 2` in `parseWorkflowDefinition`, with strict runtime parsing and default-value normalization for each node type.
  * Add `outputs?: Record<string, unknown> | null` and `selectedBranch?: string | null` to `WorkflowAttempt`.
  * Add these methods to `WorkflowClient` ([apps/desktop/src/lib/workflow.ts](file:///D:/CodingProject/open-science/apps/desktop/src/lib/workflow.ts)):
    * `capabilities()`: Get available Experts, MCP Servers/Tools, Skills, and the node catalog for the current workspace.
    * `validate(definition)`: Request host-side preflight validation.
    * `replyApproval(input)` / `submitGate(input)`: Submit deterministic-node approvals or human-gate forms.

---

### Module 6 (M6): Skills-Driven Automatic Assembly and Generation

#### 6.1 Core Skill: `runtime/skills/core/workflow-composer/`
Package as a built-in Core Skill according to the MatScope layered skill specification ([runtime/skills/README.md](file:///D:/CodingProject/open-science/runtime/skills/README.md)):
* **`SKILL.md`**:
  * Define the golden rules of workflow orchestration (**prefer deterministic nodes over Agent use**: choose `code` for data cleaning/statistical figures, `tool`/`http` for literature search/API retrieval, `if_else` for routing, and `agent` or `llm` only for open-ended reasoning and synthesis).
  * Define the standard four-step assembly sequence: **capability discovery (`workflow_list_capabilities`) → topology and variable design → local static validation (`workflow_validate`) → request save or run (`workflow_save` / `workflow_run`)**.
* **`references/node-schemas.md`**: Exact JSON structures for all 10 node types, variable syntax `{{#nodes.id.outputs.key#}}`, and `when` conditions.
* **`references/patterns.md`**: Four common research patterns (search-deduplicate-analyze pipelines, code-generation-test-self-correction loops, parallel multi-perspective reasoning with an `if_else` quality gate, and human-approved publication gates).
* **`scripts/validate_workflow.py`**: A standard-library-only local checker for Agents after assembly, validating cycles, isolated nodes, misspelled variable references, and path validity to reduce unnecessary RPC round trips.

#### 6.2 OpenCode Plugin Tool Upgrades ([runtime/osd-plugin/workflow.ts](file:///D:/CodingProject/open-science/runtime/osd-plugin/workflow.ts))
* **Reduce the persistent system prompt**: Compress `WORKFLOW_ORCHESTRATION_SYSTEM` into a concise trigger that directs the Agent to load `workflow-composer` when multi-step orchestration is needed, reducing ordinary-session context overhead.
* **Add or upgrade tools**:
  * `workflow_list_capabilities` (retain the `workflow_list_experts` compatibility alias): Return `engineStatus`, `experts`, `mcpTools` (names and argument summaries), `skills`, and `supportedNodeKinds` through one Gateway request.
  * `workflow_validate`: Invoke host `validation::definition` plus the active scheduler's `validate_definition`, returning errors precisely located by `nodeId`.
  * `workflow_save`: Save the assembled workflow to the project library (`scope: "project"`) after user permission confirmation, for further editing in the UI canvas.
  * `workflow_run`: Upgrade `ComposeWorkflowInput` and `normalizeWorkflowDefinition` to support every `v2` node and workflow `inputs`; use `ctx.permission.assert` to display each deterministic node's resource requirements (for `code`/`http`/`tool`, for example) clearly to the user.

#### 6.3 Unified UI Generator ([workflow_generation.rs](file:///D:/CodingProject/open-science/crates/osd-core/src/workflow_generation.rs))
* Upgrade `planner_prompt` to inject the same concise node schema as `workflow-composer` and the current workspace `capabilities` rather than only an `eligible` expert list. Relax `parse_generated_definition` restrictions on `v2` deterministic nodes so that goal-based UI generation can directly produce hybrid graphs.

---

### Module 7 (M7): Visual Canvas and Studio UI

#### 7.1 Left-Panel Refactor ([WorkflowsPage.tsx](file:///D:/CodingProject/open-science/apps/desktop/src/app/routes/WorkflowsPage.tsx))
Upgrade the existing two node cards to a collapsible, four-category palette supporting both drag-and-drop and click-to-add:
* **AI reasoning**: `Agent expert`, `Lightweight LLM`
* **Tools and code**: `Code script`, `MCP Tool`, `HTTP request`
* **Data transformations**: `Join`, `Jinja template`, `JSON extraction`
* **Control and collaboration**: `Conditional branch (If/Else)`, `Batch/Loop`, `Human Gate`, `Subworkflow`

#### 7.2 Canvas and Preview Enhancements ([WorkflowCanvas.tsx](file:///D:/CodingProject/open-science/apps/desktop/src/components/workflow/WorkflowCanvas.tsx), [DagPreview.tsx](file:///D:/CodingProject/open-science/apps/desktop/src/components/workflow/DagPreview.tsx))
* **Differentiated node cards**: Use distinct icons and left color bars by category (AI purple/blue, code/tools cyan, data orange, control yellow, and human gates green). Display key bindings directly in summaries, such as `python`, `MCP: paper-search`, or `GET https://...`.
* **Multi-output handles and branch edges**: Render multiple named `Handle` elements, including `Default`, for each `if_else` branch. Connecting an edge writes the appropriate `when` condition into the target node and displays a branch-label badge on the edge.
* **Run-state visualization**: Add gray `Skipped` styling, collapsible structured `outputs` JSON viewers, and inline `HumanGate` review forms to `DagPreview` and `NodeReceipt` (fully responsive at 390px).

#### 7.3 Node Property Forms and Template Upgrades
* Render type-specific configurations in the right inspector for the selected `kind`, with a unified **`{{ Insert upstream variable }}` selector** listing all valid upstream `outputs` and `artifacts`.
* Upgrade built-in examples in [workflowTemplates.ts](file:///D:/CodingProject/open-science/apps/desktop/src/lib/workflowTemplates.ts), for example adapting `literatureReview` and `dataAnalysis` into hybrid examples combining deterministic tool/script preprocessing, an `if_else` quality gate, and an `agent` synthesis step.

---

## 3. Phased Delivery and Acceptance Gates

| Phase | Modules | Deliverables | Verification gate |
| :--- | :--- | :--- | :--- |
| **Phase 1: Schema and data bus** | M1 + M2 + M5 (partial) | `v2` protocol types, decoupled SQLite compatibility, variable resolver, `minijinja` and condition evaluation, and static validation | `cargo test -p osd-core` passes lossless `v1` loading, all `v2` validation, and loop/injection interception tests |
| **Phase 2: Hybrid execution and dual scheduling** | M3 + M4 | `DeterministicExecutor` (`template`/`if_else`/`http`/`code`/`tool`/`llm`/`human_gate`/`loop`), host-native approvals, and dual Python bridge integration | End-to-end tests: `if_else` branch skipping (`Skipped`) + `any_settled` joining, `code` approval interception and SHA-256 receipts, and both `LangGraph` & `EvoFlow` engines |
| **Phase 3: Skills-driven assembly** | M6 | `workflow-composer` Core Skill, `workflow_list_capabilities` / `workflow_validate` / `workflow_save` plugin tools, and the `workflow_generation.rs` upgrade | From a natural-language goal in OpenCode, verify that the Agent queries capabilities through its Skill, creates a hybrid DAG, passes `workflow_validate`, and runs after user confirmation |
| **Phase 4: Studio UI and templates** | M5 + M7 + M8 | Category palette, multi-branch canvas, type-specific property forms, variable picker, `human_gate` forms, hybrid templates, and i18n copy | `pnpm brand:check && pnpm typecheck && pnpm lint && pnpm test` and `cargo test -p osd-core` all pass; desktop and 390px Gateway Web browser checks pass |

---

## 4. Risks and Boundaries

1. **Security must not regress**: `code` and `http` nodes default to manual approval. Read/write access outside the current `workspace` and disclosure of OS keychain credentials are strictly forbidden. `loop` has hard caps for iteration count and total Assignment budget.
2. **Protect the context budget**: Do not embed extensive node documentation in `WORKFLOW_ORCHESTRATION_SYSTEM`; all detailed assembly knowledge belongs in `workflow-composer`, loaded on demand.
3. **Version evolution with rollback**: Existing saved `v1` workflows and historical run snapshots remain readable/executable; no forced migration of existing project files.
