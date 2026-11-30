# MatScope Workflow Node Schemas (schemaVersion: 2)

Top-level `Definition` contract:
```json
{
  "schemaVersion": 2,
  "title": "Short title",
  "goal": "Overall objective",
  "inputsSchema": [
    { "key": "query", "label": "Query", "fieldType": "string", "required": true }
  ],
  "defaultInputs": {},
  "nodes": [],
  "limits": { "maxParallelNodes": 2, "maxNodes": 12, "maxAttempts": 2, "maxAssignments": 24 }
}
```

## Variable Syntax
- Global inputs: `{{#inputs.<key>#}}`
- Upstream structured outputs: `{{#nodes.<nodeId>.outputs.<path>#}}`
- Upstream handoff summary: `{{#nodes.<nodeId>.handoff.summary#}}`
- Filters: `| json`, `| pretty_json`, `| length`, `| upper`, `| lower`, `| trim`, `| join(", ")`, `| default("fallback")`
- Inside `loop`: `{{#loop.item#}}`, `{{#loop.index#}}`

## Conditional Edge (`when`)
Attach to any downstream node (must also include `sourceNode` in `dependsOn`):
```json
"when": { "sourceNode": "gate_check", "branchId": "pass" }
```

## Node Kinds

1. `agent`:
   `{ "kind": "agent", "id": "synth", "expertId": "literature-researcher", "goal": "...", "model": { "kind": "inherit-expert" }, "dependsOn": [], "skills": [], "inputs": [], "viewpoint": null, "outputContract": { "artifacts": [], "requireEvidence": false } }`
2. `llm`:
   `{ "kind": "llm", "id": "classify", "dependsOn": ["fetch"], "model": { "kind": "inherit-expert" }, "systemPrompt": "...", "userPrompt": "Classify: {{#nodes.fetch.outputs.data#}}", "temperature": 0.2 }`
3. `code`:
   `{ "kind": "code", "id": "clean", "dependsOn": [], "language": "python", "script": "import json, os\nwith open(os.environ['SCIMESH_OUTPUT_JSON'], 'w') as f: json.dump({'ok': True}, f)", "outputContract": { "artifacts": [], "requireEvidence": false } }`
4. `tool`:
   `{ "kind": "tool", "id": "ls", "dependsOn": [], "serverId": "matscope", "toolName": "list_files", "arguments": { "path": "." } }`
5. `http`:
   `{ "kind": "http", "id": "api", "dependsOn": [], "method": "GET", "url": "https://api.crossref.org/works?query={{#inputs.query#}}", "extractJsonPath": "message.items" }`
6. `template`:
   - Join: `{ "kind": "template", "id": "join", "dependsOn": ["a", "b"], "template": "join", "joinMode": "all" }` (`joinMode: "any_settled"` for conditional branches)
   - Jinja render: `{ "kind": "template", "id": "fmt", "dependsOn": ["a"], "template": "jinja", "source": "Result: {{#nodes.a.outputs.value#}}" }`
   - JSON extract/map: `{ "kind": "template", "id": "map", "dependsOn": ["a"], "template": "json_extract", "source": "nodes.a.outputs.data.items" }`
7. `if_else`:
   `{ "kind": "if_else", "id": "check", "dependsOn": ["clean"], "branches": [{ "id": "pass", "label": "Pass", "condition": "nodes.clean.outputs.ok == true" }], "defaultBranchId": "fail" }`
8. `loop`:
   `{ "kind": "loop", "id": "batch", "dependsOn": ["fetch"], "mode": "for_each", "itemsExpr": "nodes.fetch.outputs.data", "maxIterations": 10, "bodyNodes": [...] }`
9. `human_gate`:
   `{ "kind": "human_gate", "id": "review", "dependsOn": ["draft"], "prompt": "Approve report?", "reviewArtifacts": ["workflows/report.md"], "formFields": [{ "key": "comment", "label": "Notes", "fieldType": "string", "required": false }] }`
10. `subworkflow`:
    `{ "kind": "subworkflow", "id": "sub", "dependsOn": [], "workflowId": "saved-1", "scope": "project", "inputMapping": { "topic": "{{#inputs.topic#}}" } }`
