# EvoFlow workflow integration and OpenCode model configuration

Status: complete SDK integration implemented and locally verified, updated 2026-11-27. The earlier
`matscope-local` scheduler was an independent Rust implementation and did not
satisfy the requested EvoFlow integration. It has been replaced by the complete
pinned `evoflow-harness` Python package. An AST/function extraction proof is
retained only as development evidence and is not the production SDK.

The latest user requirements supersede the earlier draft/publication UX:

- Generated and manually assembled workflows are temporary by default.
- Only an explicit Save adds a workflow to the library.
- Built-in workflows and custom project workflows appear in two tables.
- All workflows are editable in a dedicated drag-and-drop builder.
- A saved project workflow can be promoted to the built-in application library.
- There is no user-facing draft or publication step. Run freezes an internal
  execution snapshot without automatically adding a library entry.
- Workflow scheduling uses the complete EvoFlow SDK. OpenCode is the only
  conversational/model executor in this delivery.

Date: 2026-11-26. MatScope baseline: `021457026afecc15f62e2b142da97d6058145a57`.
Bundled OpenCode version: `2.2.5`, pinned in `packages/sdk/src/types.ts`.
Upstream workflow source examined: [EvovexAI/EvoFlow](https://github.com/EvovexAI/EvoFlow),
revision [`394cf42e52d1ddb4e5ee2c2b9a57057068e0dd0c`](https://github.com/EvovexAI/EvoFlow/tree/394cf42e52d1ddb4e5ee2c2b9a57057068e0dd0c), release commit 1.3.56.

## Scope and implementation order

Deliver model configuration in Settings first, then native OpenCode expert
execution, then durable DAG scheduling. All workflow Agent nodes use MatScope's
bundled OpenCode and its existing scientific profiles, Skills, MCP connections,
approval paths, and history. No additional conversational runtime adapters,
context-role emulation, cross-runtime expert protocol, or second provider system
are part of this plan.

Use EvoFlow's original workflow runtime, dependency resolver, and claimant.
Rust retains durable native intents, approvals, artifact admission, receipts,
and fencing. It must not implement a second readiness algorithm or silently
fall back when the SDK is missing. Historical `matscope-local` runs retain their
identity, can be inspected/exported, and require an explicit new run to migrate.

EvoFlow uses PolyForm Noncommercial 1.0.0 and is source-available rather than
OSI open source. Personal research use and commercial redistribution have
different license implications. The SDK is installed externally by an explicit
user action; this does not establish permission for commercial redistribution.
License concerns must never result in silently substituting another scheduler.

The verified package is `evoflow-harness` version `1.3.56` from the fixed Git
revision above. Neither `evoflow-harness` nor `evo-flow` is published on PyPI at
the checked endpoints. The PyPI package named `evoflow` is an unrelated older
TensorFlow project. Installation uses the complete source package and all
declared dependencies in an application-private CPython 3.12 environment.
CPython 3.13 cannot satisfy the upstream `tree-sitter-languages` wheel dependency.

The first useful milestone is a user-configured model selected in Settings and
used by one correctly bound native expert. The first workflow milestone is two
research branches followed by synthesis, with verifiable ownership, approvals,
and recovery. The user requested planning before modification. Code changes
started after this plan's scope and first acceptance scenario were reviewed.

## Implementation record

The implementation adds typed model settings operations, per-model enablement,
explicit native inference tests, frozen native expert bindings, and a durable
SQLite DAG host. Desktop and owner-token Gateway clients share SDK contracts.
Gateway accounts cannot manage the owner's global models or workflows.

The workflow builder supports Agent nodes and deterministic joins, dependencies,
per-node viewpoints, inherited or pinned models, input/output contracts, node
positions, direct editing, explicit saving, and direct temporary runs. Run views expose
attempts, model/profile fingerprints, pending approvals, evidence, artifact hashes,
pause/resume/cancel, retry, uncertain-attempt acknowledgement, fork, export, and
consistent database backup. It also supports explicit natural-language planning
through the native OpenCode `experiment-planner`; generated graphs stay temporary
until the user saves or runs them.

An existing run can seed an editable temporary workflow. A subsequent Run creates
a new frozen execution record with the edited bindings. Start requests retain
their identity across uncertain responses. Editing library definitions does not
rewrite a running execution. Version numbers are storage/concurrency metadata,
not a separate publication action for the user.

The backend persists intent before native dispatch, fences late receipts, checks
artifacts before releasing dependents, and reconciles actual OpenCode sessions.
Stopping/restarting the runtime fences existing workers before the new generation
can dispatch. Historical user messages or stale busy timestamps do not establish
that a restarted runtime is still executing a turn. Cancellation coordinates with
the dispatch gate; it cannot undo external work already accepted.

Model selection policy is checked in the UI SDK, host admission, and the native
OpenCode context hook, including delegated turns. It never silently substitutes
a different model. The app uses its bundled OpenCode 2.2.5 and private configuration,
not the configuration of a separately installed global CLI. Pi, Codex, Claude Code,
and cross-runtime expert adapters are outside this delivery.

Known limits remain explicit: viewpoints are separate assignments in the same
workspace, not blinded experiments or filesystem sandboxes; the assignment budget
counts node dispatches rather than tokens/tool calls; condition nodes, loops,
live graph mutation, aggregate automatic review, and external batch-job recovery
are not implemented. Model tests observe specific requests and do not guarantee
future provider availability. Three-platform release packaging and OS credential
services must be verified on their actual operating systems.

Stored connectivity/tool-test observations do not currently impose a mandatory
capability-test gate on DAG admission. The host verifies the selected native
model and policy, while actual provider or tool incompatibility can still fail
an attempt. Per-run parallelism is bounded, but provider-wide slot scheduling
and exclusive file-write ownership between experts are not implemented.
Parallel branches must use separate output paths or explicit dependencies
when their work could overwrite shared files.

Workflow assignments and model-validation sessions do not trigger ordinary chat
auto-review or turn-completion notifications. When the frontend has not loaded
a session yet, it resolves the actual native metadata before those effects.
An unreadable or disconnected session cannot initiate review. Ordinary user
sessions retain their existing review behavior.

## Baseline implementation and original gaps

The following inventory records the source baseline examined before implementation.
Its planned extensions describe the original work, not the current remaining
gaps. Current behavior and limits are recorded above. Source inspection alone
does not establish live provider access or runtime recovery.

| Area | Existing implementation | Planned extension |
| --- | --- | --- |
| Configuration ownership | Bundled OpenCode uses the app-private `runtime/agent/agent.json`, profile, XDG directories, and OS credentials store | Keep the existing host configuration authority; never edit the user's global OpenCode configuration |
| Custom providers | `SettingsPage.tsx:1378` has an add form for name, protocol, base URL, API key, model IDs, and context; `OpenCodeClient.ts:1420` persists it | Add editing of an existing provider and its individual models |
| Protocol choices | The UI currently supports OpenAI-compatible and Anthropic-compatible endpoints | Validate protocol choices against pinned OpenCode; keep SDK package identifiers internal to the adapter |
| Model metadata | `CustomProviderModel` supports name, context, cost, modalities, reasoning, and variants; GUI exposes model IDs and context | Add per-model editing; extend the validated boundary for output limits before exposing that field |
| Model discovery | `model_probe.rs` reads `/models` or Ollama tags/show; authentication is supported | Keep discovery distinct from real inference and tool-call validation |
| Model visibility | Catalog retirement flags filter some choices; favorites and recents are local UI preferences | Add host-managed user enable/disable selection, separate from catalog retirement and verified accessibility |
| Default model | Settings and Gateway already support the global default | Preserve this path; show the effective selection and invalid references |
| Per-Agent model | `AgentModelsCard` supports model and effort; `SpecialistEditor` also edits specialist models | Use the same effective catalog and configuration-source view; include Build/Plan, experts, and existing utility roles |
| Model deletion | Host supports deleting a complete provider; config patches deep-merge model maps | Add explicit nested model removal and field clearing; omitting an entry does not delete it |
| Apply lifecycle | Ordinary model changes use config watch; new secret references and specialist save/delete can restart the runtime | Show saved/applied/error state and guard changes that affect active work |
| Gateway | `/v1/agent-config` allows only a default-model patch; provider and per-Agent editing are not supported | Add typed host operations for the new Settings functionality instead of exposing arbitrary config PATCH |
| Expert dispatch | Normal composer dispatch resolves Build/Plan; `listAgents()` exposes catalog identity only | Add dedicated native expert dispatch and a trusted effective-binding query |
| Workflow persistence | `runs.db` is a disposable index; some provenance collection depends on frontend events | Add durable workflow/host stores and backend collection |

## Settings design

Use one `ModelConfigurationCard` for provider/model CRUD, alongside
`AgentModelsCard` and the existing specialist editor. The native service sign-in
catalog is collapsed and loaded only on request; its hundreds of integrations
are not presented as configured providers. OpenCode configuration remains authoritative for actual provider/model
definitions. App-managed metadata records user selection preferences and probe
observations without duplicating complete provider records.

Settings has three connected activities: manage providers and their models,
choose models allowed for new work, and assign defaults to existing roles.
The normal chat picker, expert picker, and workflow editor use the same host-derived
selectable catalog. Favorites remain convenience preferences, not availability
or execution rules.

### Provider and model editing

Support the following operations through validated SDK/host commands:

- Add or edit a custom provider's display name, supported protocol, base URL,
  and authentication reference. Preserve the provider ID on an ordinary edit.
- Add a model by its actual upstream ID even when automatic discovery is missing
  or blocked. Discovery is optional and must not prevent manual configuration.
- Edit each custom model's display name, context window, supported output limit,
  supported input/output modalities, reasoning/variant settings, and optional
  known pricing. Expose only fields accepted by the pinned runtime schema.
- Distinguish unchanged fields, explicit values, and explicit clearing. Implement
  actual nested removal instead of relying on deep-merge omission.
- Enable or disable models for new selections and workflow admission. Keep
  disabled or removed identities visible in existing assignments and history.
- Remove a custom model/provider only after showing references in defaults,
  expert settings, workspace settings, drafts, and active workflow bindings.
  Preserve historical identity and records.

Treat the bundled model catalog as upstream data. Do not modify bundled files or
claim that every advertised model is accessible to this account. Supported local
configuration overrides must be checked against OpenCode 2.2.5. When an override
is unsupported, offer a separate custom endpoint/model rather than guessing
engine configuration fields such as `enabled_models`.

Store the selectable-model policy in host-owned metadata. Filtering a browser
picker alone is insufficient: the host also rejects new assignments targeting a
user-disabled model. This check covers new MatScope chat turns, expert dispatch,
and workflow admission, including old panes that still display a disabled choice.
Native delegated turns require the same verified profile/admission enforcement.
Availability does not grant workspace or tool permissions.
Unknown context, output, capability, or pricing values stay unknown. Do not write
a guessed 128k context window or mark an unknown model as free.

### Discovery, validation, and errors

Keep three facts separate in the UI: the model is listed, the user enabled it,
and a particular configuration passed a particular test. A configured credential
or a successful `/models` response does not prove chat access, quota, reasoning,
attachments, or tool calling.

Provide a user-triggered model test with an explicit scope:

Use the bundled OpenCode's actual provider/model adapter and effective settings
under a dedicated probe policy denying research filesystem writes and shell
execution. An inert test tool is the only permitted tool-call fixture. Do not
create a second provider-client matrix or test a different protocol than the
one normal expert execution uses. Attribute these calls as model validation,
with actual usage where observable, and do not trigger independent review.

1. Resolve the selected provider/model and current configuration revision through
   the host. Validate the URL and schema without sending a request.
2. On the user's explicit test action, make one small inference request with a
   stated timeout and bounded output. Describe that it may consume provider quota.
   Use the normal remote-connection approval policy; do not auto-test on save.
3. Record authentication, permission/region, missing-model, quota/rate-limit,
   protocol mismatch, network/timeout, and response failures as distinct categories.
   Show a sanitized actionable error and timestamp.
4. Offer a separate opt-in tool-call compatibility test for agent execution. A
   chat response alone does not prove agent tool support. The fixture has no
   filesystem, shell, dependency-install, or other research side effects.
5. Store test type, observed outcome, timestamp, and non-secret configuration
   fingerprint. Configuration/key changes invalidate matching success indicators.
   Transient failures do not permanently disable a model or trigger automatic
   substitution/repeated paid tests.

A last successful test is an observation, not a guarantee of future access.
Runtime failure remains possible and must be returned with the actual model
identity. Do not silently replace it with another paid or builtin model.

### Defaults, experts, and configuration scope

The app-wide default remains editable. Each existing role can inherit its default
or select a model/variant from the same usable catalog. Specialist edits preserve
stable IDs, instructions, Skills, connector restrictions, and independent review
rules. Switching a model clears an incompatible reasoning variant.

Show whether a displayed effective value comes from the session, workspace,
expert/role, or app default. Workspace overrides are already applied in the
trusted profile layer and can supersede an app expert default. Do not implement a
second precedence algorithm in Settings or the DAG service:

- Normal chat currently resolves pane override, configured Build/Plan model,
  then global default (`runtime.ts:2917`).
- Existing runtime-agent project overrides resolve
  `project.agent[id].model`, then `project.model`, then `current.model`
  (`agent-profile.ts:193`).
- Project roles resolve `project.agent[id].model`, then `role.model`, then
  `project.model`, then `parent.model` (`agent-profile.ts:213`).

A trusted effective-binding query must report the actual loaded model, variant,
profile revision, relevant provider/model configuration fingerprint, permissions,
and sources. Missing/disabled models or unsupported variants block assignment.
The current ordinary default fallback must not be reused for frozen workflow
bindings. Replacing a configured missing model in Settings should show the proposed
replacement and require an explicit choice, especially across providers or costs.

### Saving and applying configuration

Use the existing `ConfigStore`, host config validation, and OS-store protection.
Keys must not enter the plan, workflow snapshots, provenance, logs, crash reports,
exports, or browser/local preference storage. Reads return metadata and masked
credential presence. Configuration previews never contain secret values.

A save operation returns a configuration revision and an apply observation.
The UI shows saved, applied, busy/pending, or failed based on actual host/runtime
state. Do not promise that every change applies without interruption. New secret
references can restart OpenCode (`runtime.rs:3209`), and specialist save/delete
currently restart it (`specialists.rs:325`).

Before an operation that changes an active model definition, endpoint, expert
profile, or requires a restart, inspect affected sessions and workflow attempts.
Let active work drain before ordinary changes apply; preserve the edited form
while application is blocked. Coordinate all host writers, not only the Settings
button. The existing catalogue idle check covers only a bounded recent session
list and is not a complete workflow admission guard.

Default selection changes can affect future unpinned chat turns without rewriting
active turns or frozen workflow bindings. Definition changes to a bound model
must not silently alter later nodes of an existing run. Pause affected admission.
Revalidation may resume that run only when the observed binding/fingerprint still
matches its frozen snapshot. A changed endpoint, model definition, or expert
configuration requires a fork for unstarted work with a new binding snapshot,
not rebinding inside the original run. Already completed work keeps its original
attribution. A revision never resets the spent budget.

Credential revocation and permission tightening require immediate admission
rechecks and cancellation where possible, followed by outcome reconciliation.
They must not wait for a convenient model-settings rollout. Do not claim rollback
of a remote request already executed.

### Desktop and Gateway

Keep the existing Gateway global-default-model operation. Add the planned
provider/model management, discovery, validation, and role-model operations through
specific authenticated host endpoints with the same validation, approvals, secret
handling, and apply guard as desktop. Do not open arbitrary agent-config PATCH or
make the browser contact the provider with a stored API key.

The browser submits an explicit secret write through the authenticated host
operation without persisting the key; the host stores it in the OS credential
store. Inspect and test commands use the host-held credential reference. Native
OS login/import dialogs that cannot work remotely are hidden in web mode. Common
model-management controls are completed for desktop and Gateway before the feature
is declared shipped, including 320px and 390px layouts.

## Scheduler selection context

Public-source comparison, checked on 2026-11-26. The deployment/capability column
summarizes upstream documentation; the fit column is a MatScope design assessment,
not a completed integration test.

| Candidate and source | License checked | Deployment/capability | Fit for MatScope |
| --- | --- | --- | --- |
| [Dagu, pinned revision](https://github.com/dagucloud/dagu/tree/dc9f9f95fd9a3983e86fc4855f88520aa0307e94) | GPL v3; older MIT descriptions do not describe this revision | Cross-platform single binary, YAML DAGs, local execution without an external database or broker | Simplest desktop deployment candidate; expert/approval/session recovery still requires the host bridge and distribution compliance |
| [LangGraph](https://docs.langchain.com/oss/python/langgraph/overview) | [MIT library](https://github.com/langchain-ai/langgraph/blob/main/LICENSE) | Programmable graph/state runtime with checkpointer-based persistence | Suitable for explicit agent state and branching; workflow publication, session ownership, and external-execution reconciliation still need implementation |
| [Temporal](https://docs.temporal.io/temporal) | [MIT server](https://github.com/temporalio/temporal/blob/main/LICENSE) | Durable code workflows with Service/database and SDK Workers | Strong recovery infrastructure, with higher service/storage cost for a local desktop bundle |
| [Prefect](https://docs.prefect.io/v3/concepts/tasks) | [Apache-2.0](https://github.com/PrefectHQ/prefect/blob/main/LICENSE) | Python tasks/flows, concurrency/retry/cache and self-hosted state services | Good for Python research pipelines; adds packaging and requires expert/approval adapters |
| [EvoFlow, pinned revision](https://github.com/EvovexAI/EvoFlow/tree/394cf42e52d1ddb4e5ee2c2b9a57057068e0dd0c) | PolyForm Noncommercial; not OSI open source | Complete `evoflow-harness` source package, workflow/admin APIs, DAG scheduler and persisted reconciliation | User-selected engine; integrate the full package with native OpenCode callbacks and explicit external installation |

If an OSI-open-source-only license is mandatory, EvoFlow does not satisfy it.
Dagu is the simpler desktop deployment alternative, while LangGraph is a
permissively licensed graph-library alternative. The user has selected EvoFlow;
the alternative comparison is research context, not authorization to replace it.
Only OpenCode executes workflow Agent nodes in this scope.

## Target architecture and ownership

```mermaid
flowchart TD
    SETTINGS[Settings provider and model controls] --> SDK[OpenCodeClient and WorkflowClient]
    UI[Workflow library and drag-and-drop builder] --> SDK
    SDK --> HOST[Rust host configuration and workflow API]
    HOST --> CONFIG[App-private OpenCode configuration and OS credential store]
    HOST --> CONTROL[Durable native host and SQLite receipts]
    CONTROL --> EVO[Complete pinned EvoFlow SDK]
    EVO --> APPS[SDK definition validation and application revisions]
    EVO --> CLAIM[Original DAG resolver and claimant]
    CLAIM --> EXEC
    CONTROL --> EXEC[Host native expert executor]
    EXEC --> OC[Bundled OpenCode expert sessions]
    OC --> AUTH[Existing approvals, Skills, MCP, and host tools]
    OC --> COLLECT[Backend event and provenance collector]
    COLLECT --> HOST
```

The complete EvoFlow SDK validates compiled definitions and owns dependency
readiness and native SDK claims. The SDK's registered task-tool callback bridges
these decisions to MatScope. The Rust host bounds native admission and owns
immutable execution receipts, retry budgets, fencing, and recovery. Its executor
resolves the loaded native profile and handles actual OpenCode sessions.

Rust owns configuration writes and apply guards, actual expert/model resolution,
execution intents/receipts, node policy, session/job ownership, approvals, and
research provenance. OpenCode owns model turns, native tool execution, and its
chat history. The frontend is a client and observer; it never calls OpenCode
directly and is not a required worker process for recovery.

Remote workflow and configuration operations use the existing authenticated
Gateway. Research inputs and outputs resolve within the assigned workspace.
The complete SDK is installed from a checksum-pinned archive in a private
environment. The bridge imports the original modules, checks their source
locations and the full source manifest, and never replaces algorithm modules.
Missing dependencies or a revision mismatch block execution and remain visible.

| Implementation location | Planned responsibility |
| --- | --- |
| Existing Settings components and specialist editor | Provider/model editing, enabled choices, tests, effective model sources, and apply state |
| `packages/sdk/src/OpenCodeClient.ts` and existing `ConfigStore` | Typed model/config operations; preserve UI/runtime separation |
| Existing `agent_config`, `model_probe`, `model_catalog`, and specialist host modules | Validation, explicit nested deletion, credential protection, capability observations, and configuration impact/apply guards |
| `runtime/osd-plugin/` | Trusted effective-profile query and enforceable node restrictions |
| `packages/sdk/src/workflow.ts` and `workflow/types.rs` | Versioned workflow, assignment, and handoff contracts with boundary validation |
| `crates/osd-core/src/workflow_runtime.rs` | Effective native expert resolution, execution bridge, observations, and model probes |
| `crates/osd-core/src/workflow/` | Native admission, intents, receipts, artifact validation, SDK process boundary, library scopes and recovery |
| `runtime/workflow/` | Full SDK adapter, complete-package source manifest, official admin API calls and registered native delegate |
| Existing Gateway, Tauri, and provenance modules | Typed controls, snapshots, durable event collection, and recovery |

### Workflow assembly and library behavior

The library has two tables: built-in application workflows and custom workflows
in the selected project. Packaged defaults can be edited and saved as private
application overrides without modifying installation resources. Promotion copies
a saved project entry into the application library and preserves the project
entry; it does not publish it to
other users or repositories.

The builder has a module palette, an editable node canvas, and node properties.
Dragging an expert or join onto the canvas adds a node; connections define
dependencies. Dragging a workflow module expands its nodes with unique IDs and
separate artifact paths. Node positions are saved with an explicitly saved
workflow. Self-links, duplicate edges, cycles, missing experts, and unavailable
models are checked before execution. Expert Skills, MCP servers, and approved
tools use the existing native configuration, rather than invented tool adapters.

Manual assembly remains a first-class path. Explicit natural-language planning
uses an OpenCode planner to produce a temporary definition. EvoFlow's official
`generate_app` currently extracts parameters from an existing goal/step plan;
it does not autonomously invent a DAG from a single sentence. Calling that API
must not be described as LLM self-orchestration. Generated previews are kept
temporary until Save or Run; execution snapshots are separate from library entries.

Relevant complete SDK entry points are `evoflow.admin.apps.create_app`,
`update_app`, `generate_app`, `publish_app`, `list_app_revisions`, and the original
`workflow_runtime` lifecycle. Internal SDK publication required for an execution
snapshot is handled by the adapter and has no separate user-facing button.

## Native expert execution and workflow contracts

Reuse the installed OpenCode scientific specialist catalog. A node names an
actual eligible specialist and gets its effective instructions, model, Skills,
connectors, and permissions from the trusted resolver. Avoid prompt-only expert
emulation and do not broaden a specialist to primary mode for easier dispatch.
The independent Reviewer remains separate from research workers.

Prove direct turns to the pinned runtime's subagent profiles. If unsupported,
use a bounded trusted native launcher preserving real child-session attribution,
allowed experts, permissions, and the shared budget. This is an explicit
compatibility gate, not a fact established by `listAgents()`.

These APIs are design sketches, not current callable SDK methods. Boundary schemas
issue/validate domain IDs and derive the implementation types:

```ts
type NodeModelPolicy =
  | { kind: "inherit-expert" }
  | { kind: "pinned"; modelId: ModelId; variant: VariantId | null };

type WorkflowNode =
  | {
      kind: "agent";
      id: NodeId;
      expertId: AgentId;
      model: NodeModelPolicy;
      viewpoint: Viewpoint | null;
      dependsOn: readonly NodeId[];
      inputs: readonly ArtifactBinding[];
      outputContract: OutputContract;
      requestedCapabilities: CapabilitySubset;
      delegation: "scheduler-owned";
    }
  | {
      kind: "template";
      id: NodeId;
      dependsOn: readonly NodeId[];
      inputs: readonly ArtifactBinding[];
      template: ValidatedTemplate;
      outputContract: OutputContract;
    };
```

```ts
// Editing and running do not automatically add a library entry.
const run = await workflows.startTemporary(editedDefinition, requestId);

// Only the user's explicit Save persists a reusable workflow.
const saved = await workflows.save({
  scope: "project",
  definition: editedDefinition,
});
const updated = await workflows.save({
  id: saved.id,
  scope: saved.scope,
  expectedVersion: saved.version,
  definition: nextDefinition,
});
const builtin = await workflows.promote(updated.id, updated.version);
```

The public client also supports inspect, snapshot/watch with an event cursor,
pause/resume/cancel, explicit retry, export, and backup. Library definitions remain
editable; only an execution snapshot is immutable. Saves use optimistic version
checks. The start operation
resolves inherited settings and freezes the run's actual binding before dispatch.
Different starts can resolve different current settings, with those differences
recorded. Every dispatch rechecks current availability and policy revocation; it
does not silently select another expert, model, endpoint, or variant.

Persist `workflowRunId -> nodeId -> attemptId -> sessionId`, together with tool/job
references and the actual OpenCode version, profile/configuration fingerprints,
model/variant, selection sources, and relevant capability observations. Keep keys
out of this snapshot. Application ownership is not a fabricated native parent.
Opening a worker transcript must not permit ordinary composer dispatch to rebind
it to Build. Follow-up work goes to the coordinator or a new explicit attempt.

Persist approval request identity, node/attempt ownership, action, and resource
scope. After restart, reconcile it with the actual runtime's pending request and
recheck current policy. A new or changed request requires the normal approval
decision. A past approval is not blanket permission, and a rejected request
cannot execute.

Persist ownership before dispatch and subscribe before sending. OpenCode prompt
POST acceptance is not task completion. Wait for the matching native completion
observation; full-text updates replace the previous value for the same part.
Error, cancellation, timeout, or disconnect cannot become success on a later idle
event. An uncertain acknowledgement never justifies automatic resubmission.

Return a versioned handoff with assignment identity, complete/partial/blocked
status, findings, evidence, artifact paths, and limitations. A valid handoff and
idle event are not verified scientific success. The host validates actual files,
workspace confinement, hashes, required evidence, and the output contract before
releasing dependents.

## Collaboration, Skills, and permissions

Interactive chat retains native OpenCode delegation. Published workflows use
scheduler-owned nodes. Enforce restrictions against recursive task/subagent calls,
new workflow creation, and unbudgeted additional experts in the trusted layer.
An explicit empty expert set prohibits expert delegation. Automatic selection
proposes only installed, approved eligible experts; explicit selection permits no
substitution. Coordinator eligibility excludes hidden maintenance roles and the
independent Reviewer.

One expert with two viewpoints creates two assignments with separate sessions;
two experts have separate native profiles. Each viewpoint receives the same
versioned evidence. First analyses exclude peer conclusions, and the coordinator
preserves evidence, limitations, disagreements, and objections in the synthesis.
Majority vote does not establish correctness. Fresh sessions do not isolate shared
files: a blind comparison requires enforceable read scopes. Otherwise label the
results as separate analyses. Read-only participants return handoffs; the host
persists them under distinct output ownership.

Preserve current Skills policy (`null = all`, `[] = none`), MCP denylist behavior,
and tool approvals. Do not copy Skills or expert definitions to a second runtime.
Resolve the effective policy as the intersection of app/workspace policy, native
expert restrictions, node restrictions, delegation restrictions, and executor
capabilities. Model selection never expands permissions. Unsupported restrictions
block dispatch instead of becoming prompt guidance.

Preserve the existing user-controlled OpenCode independent review path. Run it at
aggregate completion only when settings or an explicit request authorize it. Do
not invoke Reviewer as a debate worker or per-node automatic review.

The first graph supports Agent and deterministic template nodes, fixed
acyclic dependencies, bounded parallel execution, explicit retries, and
pause/resume/cancel. Natural-language planning is explicit and user-triggered,
uses the native OpenCode `experiment-planner`, and returns a temporary graph.
The pinned EvoFlow condition validator warns that both branches execute and still
permits publication. MatScope hard-rejects condition imports until actual branch
and join semantics pass tests. A template returning a Boolean is not branch
routing. Unbounded loops, live topology mutation during execution, and recursive
native subflows remain outside this delivery.

## Persistence and recovery

| Durable authority | Writer | Contents |
| --- | --- | --- |
| `.openscience/workflows.db` | One Rust workflow host per workspace | Revisions, graph state, attempts, intents, binding/session receipts, fencing generations, event sequence |
| `.openscience/workflow-runtime.jsonl` | Rust native observation collector | Deduplicated message/model/usage/tool-status receipts without tool input/output or credentials |
| Research ledgers | Existing host recording functions | Runs, actual model use, artifact hashes, tool outcomes, optional workflow attribution |
| Search/UI indexes | Derived projections | Rebuildable views; never recovery authority |

Use separate files and writers. A cross-process lock enforces one workflow writer.
No Python process mutates these tables. A future controller must use an explicit
versioned handoff rather than sharing database writes. Keep
existing experiment run IDs distinct from workflow run IDs.

Run-level concurrency does not cap unrelated chat or other workflow activity.
The host also reserves shared resources such as workspace environment changes
and provider slots. Serialize mutations of a shared environment or final report,
and include every workflow-owned call in its budget. Do not create a separate
budget for each expert or viewpoint that multiplies the user's allowed total.

Persist admission before execution. Repeating the same attempt delivery returns
its existing receipt; a deliberate retry gets a new attempt only after the prior
attempt is resolved. A failed acknowledgement does not justify resubmission.
Lease ownership uses a generation/fencing token, and state transitions reject a
stale generation. External side effects cannot generally be fenced after they
occur; inspect real sessions/jobs before reassignment.

On startup, inspect active intents, existing sessions, pending approvals, jobs,
and output hashes. Reconcile completed-but-unreported outcomes, preserve user
pause, and mark uncertain submissions as `recovery_required`. If submission
cannot be established, pause for resolution rather than blindly replaying a
calculation. Checkpoints and ledger deduplication do not guarantee exactly-once
external execution.

Pause stops new dispatch, lets already running assignments drain under existing
approval rules, and displays `pausing` until they settle. Cancel stops future
dispatch and requests cancellation of active executions; it does not undo
completed external effects. Dependency failure blocks downstream execution.
Retry reuses validated successful inputs and preserves failure history.

Move event collection needed for workflows to the backend. Reuse current
provenance deduplication, recover across event gaps, and validate actual artifacts
before success. A node's idle event is not whole-workflow completion. Avoid
per-node auto-review; finalize the aggregate output and apply the existing
independent review policy once. Record enough evidence for export without
including API keys, authentication tokens, or private runtime configuration.

## Delivery phases and acceptance gates

Estimates assume one experienced full-time engineer. License lead time is excluded.
They are planning estimates, not a promise or a measured implementation result.

| Phase | Work | Required observable result | Estimate |
| --- | --- | --- | --- |
| P0 | Confirm workflow license/source boundary and inventory the user's needed endpoint protocols and existing models | Clear adoption basis for upstream work; model work does not wait on an unrelated scheduler license decision | 2-3 days |
| P1 | Extend existing Settings provider/model editing, manual IDs, explicit deletion/clearing, enable/disable policy, validation observations, effective defaults, and apply state | A user-configured model can be selected; unusable builtin choices can be disabled; no guessed limits or silent replacement; targeted desktop/Gateway host operations | 6-9 days |
| P2 | Implement native expert contracts, trusted effective binding, direct dispatch or bounded launcher, and durable ownership receipt | The configured native expert uses its actual model, Skills, approvals, and restrictions; OpenCode completion and verified handoff are distinct | 4-7 days |
| P3 | Integrate the complete pinned EvoFlow SDK with native callbacks, validation and host receipts | Sequential and two-branch graphs with one synthesis node; unsupported conditions/cycles/missing models reject execution; no Python provider calls | 8-12 days |
| P4 | Implement backend collection, approval recovery, job/intent reconciliation, fencing, and configuration-change admission guards | Kill/restart and uncertain-submission tests; no duplicate experiments; recording continues with UI closed; model/key changes cannot silently rebind nodes | 7-10 days |
| P5 | Complete separate library tables and drag-and-drop builder, explicit save/promotion, node views, Gateway reconnect and mobile layouts | Temporary workflows stay out of the library; all templates are editable; saved node positions reload; 320px/390px views work | 7-10 days |
| P6 | Package pinned workflow dependencies, canary templates, schema upgrades, snapshots, and rollback on three platforms | Offline startup, consistent snapshots, recovery, upgrade/rollback, app/core checks, and secure credential storage | 5-8 days |

Estimated OpenCode-only model Settings and workflow integration: roughly 8-12
engineering weeks. Validate the first Settings-to-expert milestone before
scheduler extraction. Re-estimate after P1/P2 compatibility results. This plan
contains no additional runtime-adapter rollout.

| Acceptance scenario | Observable outcome |
| --- | --- |
| Builtin model is unusable for this user | It can be disabled for new work; history retains its identity; no automatic replacement |
| Endpoint omits or rejects model discovery | Manual model-ID configuration remains possible |
| Edit/delete a custom model | Exact fields change or clear; removed keys are gone; affected references are shown and handled explicitly |
| Catalog is listed but chat is unauthorized | Discovery and inference results differ visibly, with a sanitized actionable error |
| Chat works but tools are unsupported | A separate capability result is shown; required agent capability blocks admission |
| Context/output metadata is unknown | No fabricated hard limit or free-pricing claim is written |
| Provider/key or specialist change requires restart during active work | Apply is guarded and its state is visible; ordinary changes wait for drain, revocations recheck immediately |
| Workspace override changes the expert model | The actual loaded value and source are shown; the frozen workflow binding matches the trusted resolver |
| Two experts have different configured models | Each uses its own effective model; coordinator default does not overwrite either |
| Model disappears or is disabled after a run starts | New admission blocks or requires a new edited execution; no silent fallback; previous costs remain accounted |
| Native expert attempts recursive delegation | The trusted policy denies it and records the outcome |
| One branch fails or returns invalid output | Results remain attributed; synthesis cannot consume invalid inputs |
| Runtime dies at approval or possible job submission | Pending requests/results are reconciled; no blanket replay or blind resubmission |
| UI closes or Gateway reconnects | Host execution/recording continue; cursor-based views and approvals recover |
| Reviewer is disabled or only a child finishes | Independent review does not start; authorized review occurs once at aggregate completion |

Before implementation ships, run relevant app checks
`pnpm typecheck && pnpm lint && pnpm test`, core checks
`cargo test -p osd-core`, and isolated workflow adapter tests. Use a controlled
local fixture for model protocol tests and explicit user-triggered real endpoint
checks where necessary. Do not infer live model access from mocks or a directory
listing. The implementation record and reproducible verification commands below
distinguish completed evidence from the remaining acceptance gates.

Roll out workflow starts behind a feature flag. Keep normal chat operational.
Freeze engine/schema/source revisions per run. Snapshot workflow and host stores
at a common quiescent point or recovery watermark, with unresolved intents in the
manifest. Recovery still inspects actual external effects. Rollback blocks new
starts, preserves inspect/export, and resolves active execution before changing
versions. Do not downgrade stores in place or discard uncertain job receipts.

## Evidence and remaining proof

Reproducible checks for the implementation:

```powershell
pnpm typecheck
pnpm lint
pnpm test
cargo test -p osd-core
cargo check -p researchmesh
pnpm build
```

Final observed results on Windows, 2026-11-27:

| Check | Observed result |
| --- | --- |
| `pnpm typecheck` and `pnpm lint` | Passed; branding is current |
| `node --test scripts/sync-brand.test.mjs` | 2 passed |
| `pnpm --filter @ai4s/desktop exec vitest run --maxWorkers=4` | 2,267 passed, 25 skipped; 258 files passed, 3 skipped |
| `cargo test -p osd-core -- --test-threads=2` | 471 passed, 5 ignored; doc-tests passed |
| `cargo check -p researchmesh` | Passed |
| `pnpm build` | Passed; existing large-chunk warnings remain |
| Pinned OpenCode workflow fixture | Passed against a deterministic loopback provider; no external account or paid inference |
| Complete EvoFlow SDK | 11 actual tests passed with the official locked environment; source manifest, CRUD, revisions, crash recovery, validation, dependencies and native callbacks verified |
| Persistent SDK process | 6 tests passed, including same-process reuse, deadline handling and restart |
| Full SDK installer | Actual private install, full health, activation and idempotent reinstall passed; 490.87 seconds with the cached archive and dependency copy |
| Browser checks | Drag/drop, node movement, handles, edge deletion, cycle rejection, save/reload, promotion, temporary generation and touch interactions checked at 1280px, 390px, and 320px |

The first heavily concurrent full checks exposed existing timeout/file-handle
timing failures. The final full reruns passed without changing implementation,
assertions, or timeout thresholds. Both failure and success logs remain under
the ignored `.codex-tasks/` directory. These Windows results do not establish
macOS/Linux release packaging or real-provider account access.

`scripts/dev/verify-agent-config.mjs` exercises the actual pinned binary with
isolated profiles and no inference account. `scripts/dev/verify-workflow-runtime.mjs`
uses a deterministic loopback provider and synthetic credentials. With
`OPENCODE_LIVE_BIN` set to the bundled binary, `OSD_WORKFLOW_HOST_BIN` set to a
freshly built `osd`, and the official locked EvoFlow environment selected, it
exercises the planner, complete SDK, native expert/model binding and Rust host
through the authenticated Gateway. It does not establish access to any real
provider account. Final observed results belong in `PROGRESS.md`.

The phase estimates and broader acceptance matrix above record the target,
not a claim that every possible upstream SDK capability or all
operating-system release gates have passed.

Baseline model/config sources: `SettingsPage.tsx:737,775,1146,1378,1508`,
`AgentModelsCard.tsx:135`, `SpecialistEditor.tsx:183`,
`modelCatalog.ts:57`, `configStore.ts:10,22`,
`OpenCodeClient.ts:50,1334,1420,1504`,
`agent_config.rs:11,177`, `runtime.rs:1592,3144,3209`,
`opencode_config.rs:457`, `specialists.rs:325`,
`model_probe.rs:78,171`, `model_catalog.rs:187`,
`gateway.rs:1640`, and `agent-profile.ts:193,213`.

Pinned upstream: [license](https://github.com/EvovexAI/EvoFlow/blob/394cf42e52d1ddb4e5ee2c2b9a57057068e0dd0c/LICENSE),
[runtime](https://github.com/EvovexAI/EvoFlow/blob/394cf42e52d1ddb4e5ee2c2b9a57057068e0dd0c/backend/packages/harness/evoflow/collab/workflow_runtime.py),
[scheduler](https://github.com/EvovexAI/EvoFlow/blob/394cf42e52d1ddb4e5ee2c2b9a57057068e0dd0c/backend/packages/harness/evoflow/collab/workflow_scheduler.py),
[reconciler](https://github.com/EvovexAI/EvoFlow/blob/394cf42e52d1ddb4e5ee2c2b9a57057068e0dd0c/backend/packages/harness/evoflow/collab/workflow_reconciler.py),
[validator](https://github.com/EvovexAI/EvoFlow/blob/394cf42e52d1ddb4e5ee2c2b9a57057068e0dd0c/backend/packages/harness/evoflow/collab/workflow_validator.py),
[publication tests](https://github.com/EvovexAI/EvoFlow/blob/394cf42e52d1ddb4e5ee2c2b9a57057068e0dd0c/backend/tests/test_workflow_publish_gate.py).

The complete source package is installed externally; no reduced AST scheduler is
used in production. Windows local validation is complete. macOS/Linux release
packaging, OS credential services on those systems, actual user-provider access,
upstream condition nodes, and autonomous topology mutation remain separate gates.
