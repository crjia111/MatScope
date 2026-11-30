//! Explicit natural-language workflow planning through the local OpenCode host.
//!
//! This module creates a short-lived planner session only when a caller asks for
//! a generated workflow. It never writes the workflow library or the workflow
//! SQLite store. The returned definition is parsed, checked against the native
//! expert/model policy, and validated by the complete EvoFlow SDK before the
//! caller can edit or run it.

use crate::workflow::{
    Definition, ExecutionBinding, ModelPolicy, OutputContract, WorkflowExecutor, WorkflowNode,
};
use crate::workflow_runtime::NativeExecutor;
use crate::Env;
use reqwest::Method;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

const PLANNER_TIMEOUT: Duration = Duration::from_secs(90);
const PLANNER_ID: &str = "experiment-planner";

/// Generate one editable DAG from an explicit user goal.
///
/// OpenCode performs planning. The Rust host performs all boundary checks and
/// the pinned EvoFlow SDK performs definition validation. No provider call is
/// made here beyond the user's explicit planner request.
pub fn generate(env: &Env, workspace: &Path, goal: &str) -> Result<Definition, String> {
    let goal = goal.trim();
    if goal.is_empty()
        || goal.len() > 30_000
        || goal
            .chars()
            .any(|character| character.is_control() && !matches!(character, '\n' | '\r' | '\t'))
    {
        return Err("Workflow planning goal must be nonempty text within 30000 bytes".into());
    }
    let workspace = crate::workflow_runtime::workspace_for(
        env,
        Some(&crate::artifact_file::native_path(workspace)),
    )?;
    if !workspace.is_dir() {
        return Err("Workflow workspace is not a directory".into());
    }

    let native = NativeExecutor::new(env.clone());
    let experts = native.experts(&workspace)?;
    let planner = experts
        .iter()
        .find(|expert| expert["id"] == PLANNER_ID)
        .cloned()
        .ok_or_else(|| {
            "Install the experiment-planner profile before generating a workflow".to_string()
        })?;
    let planner_id = planner["id"]
        .as_str()
        .ok_or("The workflow planner has no valid identity")?;
    let eligible = experts
        .iter()
        .filter_map(|expert| {
            let id = expert["id"].as_str()?;
            let node = planner_node(id);
            native.resolve(&workspace, &node).ok()?;
            let description = expert["description"].as_str().unwrap_or("");
            Some(json!({"id": id, "description": description}))
        })
        .collect::<Vec<_>>();
    if eligible.is_empty() {
        return Err("No eligible native workflow experts are installed".into());
    }

    // Resolve the planner through the same binding path as a real workflow
    // node. This checks its model, Settings policy, and OpenCode catalog before
    // any prompt is sent.
    let planner_node = planner_node(planner_id);
    let planner_binding = native.resolve(&workspace, &planner_node)?;
    let sdk = crate::workflow::engine::active_scheduler(env);
    sdk.health()?;
    let plan_id = random_id("plan")?;
    let attempt_id = random_id("attempt")?;
    let session = create_planner_session(
        &native,
        &workspace,
        planner_id,
        &planner_binding,
        &plan_id,
        &attempt_id,
    )?;

    let skills = crate::workflow_runtime::discover_skills(&native, &workspace)
        .into_iter()
        .filter_map(|s| {
            s.get("name")
                .or_else(|| s.get("id"))
                .and_then(Value::as_str)
                .map(|id| {
                    json!({
                        "id": id,
                        "description": s.get("description").and_then(Value::as_str).unwrap_or("")
                    })
                })
        })
        .collect::<Vec<_>>();
    let mcp_servers = crate::workflow_runtime::discover_mcp_servers(env, &native, &workspace);
    let saved_subflows = crate::workflow::library::list(env, &workspace)
        .map(|lib| {
            lib.project
                .into_iter()
                .chain(lib.builtin)
                .map(|w| json!({ "id": w.id, "scope": w.scope, "title": w.definition.title }))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let result = (|| {
        let prompt = planner_prompt_with_capabilities(
            goal,
            &eligible,
            &mcp_servers,
            &skills,
            &saved_subflows,
        );
        crate::workflow_runtime::configuration_guard(env, || {
            let _execution = crate::workflow_runtime::dispatch_guard(env)?;
            if native.resolve(&workspace, &planner_node)? != planner_binding {
                return Err("Workflow planner configuration changed before submission".into());
            }
            native.request(
                Method::POST,
                &NativeExecutor::session_path(&session, "/prompt")?,
                &workspace,
                Some(json!({"text": prompt})),
            )?;
            Ok(())
        })?;
        let deadline = Instant::now() + PLANNER_TIMEOUT;
        let mut retried_repair = false;
        let mut last_user_count_seen = 0usize;
        loop {
            let page = native.request(
                Method::GET,
                &format!(
                    "{}?limit=200&order=asc",
                    NativeExecutor::session_path(&session, "/message")?
                ),
                &workspace,
                None,
            )?;
            let messages = page
                .as_array()
                .ok_or("OpenCode planner history is unavailable")?;
            if messages.len() >= 200 {
                return Err("Workflow planner exceeded its bounded message history".into());
            }
            if messages.iter().any(message_error) {
                return Err(
                    "OpenCode planner returned an error; inspect the owned planner session".into(),
                );
            }
            let last_user = messages
                .iter()
                .rposition(|message| message["type"] == "user");
            let user_count = messages
                .iter()
                .filter(|message| message["type"] == "user")
                .count();
            let idle = messages
                .iter()
                .rposition(|message| message["type"] == "idle")
                .is_some_and(|end| last_user.is_some_and(|start| end > start))
                && user_count > last_user_count_seen;
            if idle {
                let text = messages
                    .iter()
                    .rev()
                    .filter(|message| message["type"] == "assistant")
                    .map(message_text)
                    .find(|text| !text.trim().is_empty())
                    .ok_or("Workflow planner returned no definition")?;
                let validation_attempt = (|| -> Result<Definition, String> {
                    let definition = parse_generated_definition(&text, &eligible)?;
                    for node in &definition.nodes {
                        if node.requires_model_binding() {
                            native.resolve(&workspace, node)?;
                        }
                    }
                    sdk.validate_definition(&definition, &workspace)?;
                    Ok(definition)
                })();
                match validation_attempt {
                    Ok(definition) => return Ok(definition),
                    Err(err) if !retried_repair && Instant::now() + Duration::from_secs(5) < deadline => {
                        retried_repair = true;
                        last_user_count_seen = user_count;
                        let repair_prompt = format!(
                            "SCIMESH_WORKFLOW_PLAN_V1\nYour previous JSON workflow failed host validation with error:\n{err}\nReturn ONLY one corrected JSON object without markdown fences or commentary."
                        );
                        native.request(
                            Method::POST,
                            &NativeExecutor::session_path(&session, "/prompt")?,
                            &workspace,
                            Some(json!({"text": repair_prompt})),
                        )?;
                        continue;
                    }
                    Err(err) => return Err(err),
                }
            }
            if Instant::now() >= deadline {
                return Err("Workflow planner timed out; no workflow was created".into());
            }
            thread::sleep(Duration::from_millis(350));
        }
    })();

    if result.is_err() {
        let _ = native.request(
            Method::POST,
            &NativeExecutor::session_path(&session, "/interrupt")?,
            &workspace,
            Some(json!({})),
        );
    }
    result
}

fn planner_node(expert_id: &str) -> WorkflowNode {
    WorkflowNode::Agent {
        id: "workflow-planner".into(),
        expert_id: expert_id.into(),
        goal: "Create a workflow definition from the user's goal".into(),
        model: ModelPolicy::InheritExpert,
        depends_on: Vec::new(),
        when: None,
        skills: Vec::new(),
        inputs: Vec::new(),
        viewpoint: None,
        output_contract: OutputContract::default(),
        on_error: crate::workflow::ErrorBehavior::Fail,
        retry_policy: None,
    }
}

fn create_planner_session(
    native: &NativeExecutor,
    workspace: &Path,
    planner_id: &str,
    binding: &ExecutionBinding,
    plan_id: &str,
    attempt_id: &str,
) -> Result<String, String> {
    let created = native.request(
        Method::POST,
        "/api/session",
        workspace,
        Some(json!({
            "title": "MatScope workflow planner",
            "location": {"directory": crate::artifact_file::native_path(workspace)},
            "metadata": {"ai4s": {"workflowRunId": plan_id, "nodeId": "workflow-planner", "attemptId": attempt_id}}
        })),
    )?;
    let session = created["id"]
        .as_str()
        .filter(|id| !id.is_empty() && id.len() <= 512)
        .ok_or("OpenCode did not return a planner session identity")?
        .to_string();
    native.request(
        Method::POST,
        &NativeExecutor::session_path(&session, "/agent")?,
        workspace,
        Some(json!({"agent": planner_id})),
    )?;
    let (provider, model) = binding
        .model_id
        .split_once('/')
        .ok_or("The workflow planner has no provider/model binding")?;
    let mut model_ref = json!({"providerID": provider, "id": model});
    if let Some(variant) = &binding.variant {
        model_ref["variant"] = json!(variant);
    }
    native.request(
        Method::POST,
        &NativeExecutor::session_path(&session, "/model")?,
        workspace,
        Some(json!({"model": model_ref})),
    )?;
    Ok(session)
}

fn planner_prompt_with_capabilities(
    goal: &str,
    eligible: &[Value],
    mcp_servers: &[Value],
    skills: &[Value],
    saved_subflows: &[Value],
) -> String {
    format!(
        "SCIMESH_WORKFLOW_PLAN_V1\nYou are the MatScope workflow planner. This request is planning only. Do not call tools, change workspace files, perform research, delegate, run commands, start workflows, or claim any planned work has been completed. Create an editable hybrid DAG (schemaVersion 2) for this user goal:\n{goal}\n\nEligible native experts (use only these exact ids for agent nodes):\n{}\n\nAvailable MCP servers and built-in tools (for tool nodes):\n{}\n\nInstalled skills (optional in agent.skills):\n{}\n\nSaved workflows (optional in subworkflow nodes):\n{}\n\nNode kinds available (prefer deterministic nodes for scripts/HTTP/formatting/branching, and agent/llm only for reasoning):\n- agent: {{\"kind\":\"agent\",\"id\":\"...\",\"expertId\":\"eligible-id\",\"goal\":\"...\",\"skills\":[],\"model\":{{\"kind\":\"inherit-expert\"}},\"dependsOn\":[],\"when\":null,\"inputs\":[],\"viewpoint\":null,\"outputContract\":{{\"artifacts\":[],\"requireEvidence\":false}}}}\n- llm: {{\"kind\":\"llm\",\"id\":\"...\",\"dependsOn\":[],\"model\":{{\"kind\":\"inherit-expert\"}},\"userPrompt\":\"... {{#nodes.prev.outputs.val#}}\"}}\n- code: {{\"kind\":\"code\",\"id\":\"...\",\"dependsOn\":[],\"language\":\"python|r|shell\",\"script\":\"...\",\"outputContract\":{{\"artifacts\":[],\"requireEvidence\":false}}}}\n- tool: {{\"kind\":\"tool\",\"id\":\"...\",\"dependsOn\":[],\"serverId\":\"matscope\",\"toolName\":\"list_files|read_text_file\",\"arguments\":{{}}}}\n- http: {{\"kind\":\"http\",\"id\":\"...\",\"dependsOn\":[],\"method\":\"GET|POST\",\"url\":\"https://...\"}}\n- template: {{\"kind\":\"template\",\"id\":\"...\",\"dependsOn\":[],\"template\":\"join|jinja|json_extract\",\"joinMode\":\"all|any_settled\",\"source\":\"...\"}}\n- if_else: {{\"kind\":\"if_else\",\"id\":\"...\",\"dependsOn\":[],\"branches\":[{{\"id\":\"pass\",\"label\":\"Pass\",\"condition\":\"nodes.prev.outputs.ok == true\"}}],\"defaultBranchId\":\"fallback\"}}\n- loop: {{\"kind\":\"loop\",\"id\":\"...\",\"dependsOn\":[],\"mode\":\"for_each|while\",\"itemsExpr\":\"inputs.items\",\"maxIterations\":5,\"bodyNodes\":[]}}\n- human_gate: {{\"kind\":\"human_gate\",\"id\":\"...\",\"dependsOn\":[],\"prompt\":\"Review output\",\"reviewArtifacts\":[],\"formFields\":[]}}\n- subworkflow: {{\"kind\":\"subworkflow\",\"id\":\"...\",\"dependsOn\":[],\"workflowId\":\"...\",\"scope\":\"project|builtin\",\"inputMapping\":{{}}}}\n\nReturn exactly one JSON object matching schemaVersion 2 (or 1). Do not use Markdown fences, commentary, model names, provider names, or invented experts. Every agent or llm node must use model {{\"kind\":\"inherit-expert\"}}. Keep at most 12 nodes and 8 parallel nodes.\n{{\"schemaVersion\":2,\"title\":\"...\",\"goal\":\"...\",\"inputsSchema\":[],\"nodes\":[],\"canvas\":{{\"positions\":{{}}}},\"limits\":{{\"maxParallelNodes\":2,\"maxNodes\":12,\"maxAttempts\":2,\"maxAssignments\":24}}}}",
        serde_json::to_string(eligible).unwrap_or_else(|_| "[]".into()),
        serde_json::to_string(mcp_servers).unwrap_or_else(|_| "[]".into()),
        serde_json::to_string(skills).unwrap_or_else(|_| "[]".into()),
        serde_json::to_string(saved_subflows).unwrap_or_else(|_| "[]".into()),
    )
}

#[cfg(test)]
fn planner_prompt(goal: &str, eligible: &[Value]) -> String {
    planner_prompt_with_capabilities(goal, eligible, &[], &[], &[])
}

fn parse_generated_definition(text: &str, eligible: &[Value]) -> Result<Definition, String> {
    if text.len() > 200_000 {
        return Err("Workflow planner output exceeded the result limit".into());
    }
    let candidate = text.trim();
    let candidate = if let Some(body) = candidate.strip_prefix("```json") {
        body.strip_suffix("```")
            .map(str::trim)
            .ok_or("Workflow planner returned an incomplete JSON fence")?
    } else {
        candidate
    };
    let definition: Definition = serde_json::from_str(candidate).map_err(|_| {
        "Workflow planner did not return the required workflow JSON contract".to_string()
    })?;
    crate::workflow::validation::definition(&definition)?;
    let eligible_ids = eligible
        .iter()
        .filter_map(|expert| expert["id"].as_str())
        .collect::<HashSet<_>>();
    for node in &definition.nodes {
        match node {
            WorkflowNode::Agent {
                expert_id, model, ..
            } => {
                if !eligible_ids.contains(expert_id.as_str()) {
                    return Err(format!(
                        "Workflow planner selected an unavailable expert: {expert_id}"
                    ));
                }
                if !matches!(model, ModelPolicy::InheritExpert) {
                    return Err("Generated workflows must inherit the installed expert model; edit model choices explicitly after generation".into());
                }
            }
            WorkflowNode::Llm { model, .. } => {
                if !matches!(model, ModelPolicy::InheritExpert) {
                    return Err("Generated workflows must inherit the installed expert model; edit model choices explicitly after generation".into());
                }
            }
            _ => {}
        }
    }
    Ok(definition)
}

fn message_text(message: &Value) -> String {
    if let Some(content) = message["content"].as_str() {
        return content.to_string();
    }
    message["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|part| part["type"] == "text")
        .filter_map(|part| part["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

fn message_error(message: &Value) -> bool {
    matches!(message["type"].as_str(), Some("assistant" | "idle")) && !message["error"].is_null()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document() -> Value {
        json!({
            "schemaVersion": 1, "title": "Plan evidence review", "goal": "Review evidence before analysis",
            "nodes": [{"kind": "agent", "id": "read", "expertId": "data-analyst", "goal": "Inspect supplied evidence", "model": {"kind": "inherit-expert"}, "dependsOn": [], "inputs": [], "viewpoint": null, "outputContract": {"artifacts": [], "requireEvidence": false}}],
            "limits": {"maxParallelNodes": 2, "maxNodes": 12, "maxAttempts": 2, "maxAssignments": 24}
        })
    }

    fn eligible() -> Vec<Value> {
        vec![json!({"id": "data-analyst", "description": "Data analysis"})]
    }

    #[test]
    fn generated_contract_accepts_installed_experts_without_inference_or_persistence() {
        let definition = parse_generated_definition(&document().to_string(), &eligible()).unwrap();
        assert_eq!(definition.title, "Plan evidence review");
        assert_eq!(definition.nodes.len(), 1);
        assert_eq!(definition.nodes[0].id(), "read");
        assert!(
            matches!(&definition.nodes[0], WorkflowNode::Agent { expert_id, model: ModelPolicy::InheritExpert, .. } if expert_id == "data-analyst")
        );
    }

    #[test]
    fn generated_contract_rejects_invented_experts_and_model_overrides() {
        let mut unknown = document();
        unknown["nodes"][0]["expertId"] = json!("invented-expert");
        assert!(
            parse_generated_definition(&unknown.to_string(), &eligible())
                .unwrap_err()
                .contains("unavailable expert")
        );
        let mut pinned = document();
        pinned["nodes"][0]["model"] = json!({"kind": "pinned", "modelId": "invented/model"});
        assert!(parse_generated_definition(&pinned.to_string(), &eligible())
            .unwrap_err()
            .contains("inherit the installed expert model"));
    }

    #[test]
    fn generated_contract_rejects_cycles_traversal_and_extra_fields() {
        let mut cycle = document();
        cycle["nodes"][0]["dependsOn"] = json!(["read"]);
        assert!(parse_generated_definition(&cycle.to_string(), &eligible()).is_err());
        let mut traversal = document();
        traversal["nodes"][0]["inputs"] =
            json!([{"path": "../secret", "description": "Unsafe input"}]);
        assert!(parse_generated_definition(&traversal.to_string(), &eligible()).is_err());
        let mut extra = document();
        extra["apiKey"] = json!("must-not-enter-a-definition");
        assert!(parse_generated_definition(&extra.to_string(), &eligible()).is_err());
        assert!(parse_generated_definition(
            &(document().to_string() + " trailing commentary"),
            &eligible()
        )
        .is_err());
    }

    #[test]
    fn planner_prompt_identifies_planning_and_enforces_catalog_contract() {
        let text = planner_prompt("Analyze supplied data", &eligible());
        assert!(text.starts_with("SCIMESH_WORKFLOW_PLAN_V1"));
        assert!(text.contains("Do not call tools, change workspace files"));
        assert!(text.contains("data-analyst"));
        assert!(text.contains("inherit-expert"));
        assert!(message_error(
            &json!({"type": "assistant", "error": {"secret": "raw-provider-error"}})
        ));
    }
}

fn random_id(prefix: &str) -> Result<String, String> {
    let mut bytes = [0_u8; 12];
    getrandom::fill(&mut bytes)
        .map_err(|_| "Could not create workflow planner identity".to_string())?;
    let suffix = bytes
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    Ok(format!("{prefix}-{suffix}"))
}
