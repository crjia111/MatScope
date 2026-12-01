//! Host-owned thermal workflow and its fixed scientific stage dispatcher.
use super::{Definition, WorkflowNode};
use crate::Env;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

pub(crate) const TOOL_PREFIX: &str = "thermal_research_";
const STAGES: &[&str] = &["literature", "literature-formulas", "data", "generate", "relax", "stability",
    "conductivity", "compare", "experiment", "report"];
pub(crate) const BUSY: &str = "The previous thermal stage process is still running";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Brief {
    query: String,
    required_elements: Vec<String>,
    #[serde(default)]
    excluded_elements: Vec<String>,
    #[serde(default)]
    formulas: Vec<String>,
    #[serde(default)]
    reference_formulas: Vec<String>,
    target: Target,
    #[serde(default = "ambient_temperature")]
    temperature_k: f64,
    #[serde(default)]
    pressure_gpa: f64,
    #[serde(default)]
    finite_temperature: bool,
    #[serde(default = "pool_limit")]
    known_limit: u8,
    #[serde(default = "pool_limit")]
    generated_limit: u8,
    #[serde(default = "transport_limit")]
    transport_limit: u8,
    #[serde(default)]
    experiment: bool,
    #[serde(default)]
    report_language: Option<ReportLanguage>,
    #[serde(default)]
    report_archive: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum ReportLanguage { En, Zh }

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Target {
    Point { value: f64, tolerance: Option<f64> },
    Range { min: f64, max: f64 },
}

fn ambient_temperature() -> f64 { 300.0 }
fn pool_limit() -> u8 { 10 }
fn transport_limit() -> u8 { 3 }

fn valid_formula(formula: &str) -> bool {
    !formula.is_empty() && formula.len() <= 80
        && formula.as_bytes()[0].is_ascii_uppercase()
        && formula.bytes().all(|b| b.is_ascii_alphanumeric() || b"().".contains(&b))
}

fn valid_element(element: &str) -> bool {
    matches!(element.as_bytes(), [first] if first.is_ascii_uppercase())
        || matches!(element.as_bytes(), [first, second] if first.is_ascii_uppercase() && second.is_ascii_lowercase())
}

pub(crate) fn definition(
    brief: Brief,
    admission_key: &str,
    guide_sha256: &str,
) -> Result<Definition, String> {
    if brief.query.trim().is_empty() || brief.query.len() > 2000
        || brief.required_elements.is_empty() || brief.required_elements.len() > 8
        || brief.excluded_elements.len() > 30
        || !brief.required_elements.iter().chain(&brief.excluded_elements).all(|e| valid_element(e))
        || brief.required_elements.iter().any(|e| brief.excluded_elements.contains(e))
        || brief.formulas.len() > 10 || brief.reference_formulas.len() > 10
        || !brief.formulas.iter().chain(&brief.reference_formulas).all(|f| valid_formula(f))
        || !brief.temperature_k.is_finite() || brief.temperature_k <= 0.0
        || !brief.pressure_gpa.is_finite() || brief.pressure_gpa < 0.0
        || (brief.pressure_gpa != 0.0 && !brief.finite_temperature)
        || !(0..=10).contains(&brief.known_limit)
        || !(1..=10).contains(&brief.generated_limit) || !(1..=3).contains(&brief.transport_limit) {
        return Err("Invalid thermal brief: check the formulas, elements, temperature, pressure and budgets".into());
    }
    let positive = |value: f64| value.is_finite() && value > 0.0;
    let target = match brief.target {
        Target::Point { value, tolerance } if positive(value)
            && tolerance.is_none_or(|v| v >= 0.0 && v.is_finite()) => {
            if let Some(tolerance) = tolerance {
                json!({"kind":"point","value":value,"tolerance":tolerance})
            } else {
                json!({"kind":"point","value":value})
            }
        }
        Target::Range { min, max } if min >= 0.0 && positive(max) && min < max => {
            json!({"kind":"range","min":min,"max":max})
        }
        _ => return Err("Supply a finite positive point target or an increasing target range in W/(m K)".into()),
    };
    let workflow_key = format!("thermal-{}", &hex_digest(admission_key.as_bytes())[..24]);
    let path = |name: &str| format!("results/research/{workflow_key}/{name}");
    let stage = |id: &str, parents: &[&str]| json!({
        "kind":"tool", "id":id, "dependsOn":parents, "serverId":"matscope",
        "toolName":format!("{TOOL_PREFIX}{id}"), "arguments":{},
        "outputContract":{"artifacts":[path(&format!("{id}/summary.json"))],"requireEvidence":true}
    });
    let review = json!({
        "kind":"agent", "id":"literature-review", "dependsOn":["literature","literature-formulas"],
        "expertId":"literature-researcher", "model":{"kind":"inherit-expert"},
        "goal":format!("Read the checked catalogues and their full-text paths. Write {} as JSON with status complete or partial, a papers array with one row per paper_id and status resolved or unresolved, and a structures array of actual local CIF paths as {{paper_id,path}}. Resolve a paper only with evidence that rules out a relevant reported crystal structure or identifies comparable structures. Document relevant limitations. A search result or model memory alone does not resolve a suspected structure. Optionally record verified thermal_benchmarks as {{paper_id,formula,property,evidence_type,temperature_K,conductivity_W_mK,source_unit,start,end}}. Use property lattice, evidence_type measured or calculated, and exact Unicode character offsets in the same full-text passage for the formula, temperature in K, and lattice conductivity value in the cited SI unit. Omit unverifiable benchmarks or total conductivity. Return a complete assignment once the review file exists, even when the review documents partial coverage.",path("literature-review.json")),
        "inputs":[{"path":path("literature/summary.json"),"description":"Topic search and full-text receipts"},
                  {"path":path("literature-formulas/summary.json"),"description":"Composition-specific searches and full text"}],
        "outputContract":{"artifacts":[path("literature-review.json")],"requireEvidence":true}
    });
    let data_review = json!({
        "kind":"agent", "id":"data-review", "dependsOn":["data","literature"],
        "expertId":"materials-data", "model":{"kind":"inherit-expert"},
        "goal":format!("Review the host's four-source structure and competing phase receipts against the literature. Identify plausible generation compositions drawn only from the searched formulas, and retain source gaps. Write {} as JSON with a formulas array and a rationale for each selected composition. Preserve any formulas explicitly requested by the user. Return a complete assignment when the review file exists, even if no composition was selected.",path("data-review.json")),
        "inputs":[{"path":path("data/summary.json"),"description":"Known structures and competitive phases with coverage"},
                  {"path":path("literature/summary.json"),"description":"Checked literature search results"}],
        "outputContract":{"artifacts":[path("data-review.json")],"requireEvidence":true}
    });
    let choice = json!({
        "kind":"if_else","id":"experiment-choice","dependsOn":["compare"],
        "branches":[{"id":"plan","label":"Plan validation","condition":"inputs.brief.experiment == true && nodes.compare.outputs.has_candidates == true"}],
        "defaultBranchId":"skip"
    });
    let experiment_expert = json!({
        "kind":"agent", "id":"experiment-expert", "dependsOn":["compare","experiment-choice","literature"],
        "when":{"sourceNode":"experiment-choice","branchId":"plan"},
        "expertId":"experiment-planner", "model":{"kind":"inherit-expert"}, "skills":["synthesis-planning"], "onError":"continue",
        "goal":format!("Draft preparation and validation plans for the generated shortlist. Write {} as JSON with a plans array of {{candidate_id,plan,evidence}}; plan and evidence are paths to real workspace JSON files using the synthesis-planning contract. Record unsupported conditions explicitly. Return a complete assignment if the review file exists, even when its plans carry unresolved conditions.",path("experiment-drafts.json")),
        "inputs":[{"path":path("compare/summary.json"),"description":"Validated generated shortlist"},
                  {"path":path("literature/summary.json"),"description":"Located literature evidence"}],
        "outputContract":{"artifacts":[path("experiment-drafts.json")],"requireEvidence":true}
    });
    serde_json::from_value(json!({
        "schemaVersion":2,"title":"Thermal conductivity materials research","goal":brief.query,
        "inputsSchema":[{"key":"brief","label":"Research brief","fieldType":"json","required":true}],
        "defaultInputs":{"workflowKey":workflow_key,"guideSha256":guide_sha256,
            "brief":{"query":brief.query,"required_elements":brief.required_elements,"excluded_elements":brief.excluded_elements,
                "formulas":brief.formulas,"reference_formulas":brief.reference_formulas,"target":target,
                "temperature_K":brief.temperature_k,"pressure_GPa":brief.pressure_gpa,"finite_temperature":brief.finite_temperature,
                "known_limit":brief.known_limit,"generated_limit":brief.generated_limit,"transport_limit":brief.transport_limit,
                "experiment":brief.experiment,"report_language":brief.report_language,
                "report_archive":brief.report_archive}},
        "nodes":[stage("literature",&[]),stage("data",&[]),stage("literature-formulas",&["data"]),review,data_review,
            stage("generate",&["literature","data","literature-formulas","literature-review","data-review"]),
            stage("relax",&["data","generate"]),stage("stability",&["relax","data"]),
            stage("conductivity",&["stability"]),stage("compare",&["conductivity"]),
            choice,experiment_expert,stage("experiment",&["compare","experiment-expert"]),
            {"kind":"template","id":"evidence-join","dependsOn":["compare","experiment"],"template":"join","joinMode":"any_settled"},
            stage("report",&["evidence-join"])],
        "limits":{"maxParallelNodes":2,"maxNodes":16,"maxAttempts":2,"maxAssignments":32}
    })).map_err(|error| format!("Invalid built-in thermal research definition: {error}"))
}

pub(crate) fn hex_digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|value| format!("{value:02x}")).collect()
}

pub(crate) fn is_stage(node: &WorkflowNode) -> bool {
    matches!(node, WorkflowNode::Tool {server_id, tool_name, ..}
        if server_id == "matscope" && tool_name.strip_prefix(TOOL_PREFIX).is_some_and(|stage| STAGES.contains(&stage)))
}

pub(crate) fn operations(tool: &str) -> Vec<String> {
    let labels: &[&str] = match tool.strip_prefix(TOOL_PREFIX).unwrap_or_default() {
        "literature" | "literature-formulas" => &["literature-search/search-papers", "paper-analysis/download-paper", "paper-analysis/extract-text"],
        "data" => &["materials-search/discover-materials", "materials-search/search-materials"],
        "generate" => &["crystal-generation/generate-crystals", "crystal-generation/validate-cif", "materials-novelty/check-novelty"],
        "relax" => &["structure-optimization/relax-structure", "materials-novelty/check-novelty"],
        "stability" => &["phonon-analysis/calculate-phonon", "phase-stability/calculate-hull", "phase-stability/calculate-free-energy-hull"],
        "conductivity" => &["thermal-conductivity/predict-conductivity", "thermal-conductivity/calculate-transport"],
        "compare" => &["thermal-screening/check-results", "thermal-screening/rank-candidates"],
        "experiment" => &["synthesis-planning/check-plan"],
        "report" => &["research-report/compose-research-report"],
        _ => &[],
    };
    labels.iter().map(|label| (*label).into()).collect()
}

pub(crate) fn guide(env: &Env) -> Result<(String, String), String> {
    let asset = env.resource("skills-core/materials-research/SKILL.md").ok_or("Materials research skill is missing")?;
    let text = std::fs::read_to_string(asset).map_err(|_| "Materials research skill cannot be read")?;
    Ok((hex_digest(text.as_bytes()), text))
}

pub(crate) fn execute(
    env: &Env,
    workspace: &Path,
    tool_name: &str,
    context: &Value,
) -> Result<Value, String> {
    if context["thermalResearch"] != true {
        return Err("Thermal science stages require a host-admitted research run".into());
    }
    let stage = tool_name.strip_prefix(TOOL_PREFIX).filter(|stage| STAGES.contains(stage))
        .ok_or("Unknown thermal stage")?;
    let key = context.pointer("/inputs/workflowKey").and_then(Value::as_str)
        .ok_or("Thermal workflow key is missing")?;
    let runner = env.resource("skills-core/thermal-screening/scripts/research_workflow.py")
        .ok_or("The thermal research runner is missing from the bundled skills")?;
    let venv = workspace.join(".venv").canonicalize().map_err(|_| "Install the required scientific packages in the project environment")?;
    if !venv.starts_with(workspace) {
        return Err("Project scientific environment must stay inside this workspace".into());
    }
    let python = venv.join(if cfg!(windows) { "Scripts/python.exe" } else { "bin/python" });
    let mut command = Command::new(python);
    command.args(["-B"]).arg(runner).args([stage, key])
        .current_dir(workspace).env("SCIMESH_WORKSPACE_ROOT", workspace)
        .env("PYTHONUTF8", "1").env("PYTHONDONTWRITEBYTECODE", "1")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    for (key, _) in std::env::vars_os() {
        let name = key.to_string_lossy().to_ascii_uppercase();
        if ["KEY", "SECRET", "PASSWORD", "TOKEN", "CREDENTIAL", "AUTH"].iter().any(|word| name.contains(word))
            || name.starts_with("SCIMESH_") && name != "SCIMESH_WORKSPACE_ROOT"
            || name.starts_with("OPENSCIENCE_") || name.starts_with("OSD_")
            || matches!(name.as_str(), "PYTHONPATH" | "PYTHONHOME") {
            command.env_remove(&key);
        }
    }
    if stage == "data" {
        if let Some(secret) = materials_project_key(env, workspace)? {
            command.env("MP_API_KEY", secret);
        }
    }
    let bytes = serde_json::to_vec(context).map_err(|error| error.to_string())?;
    for _ in 0..12 {
        let mut child = command.spawn().map_err(|error| format!("Could not start thermal stage: {error}"))?;
        child.stdin.take().ok_or("Thermal stage has no input channel")?
            .write_all(&bytes).map_err(|error| error.to_string())?;
        let output = child.wait_with_output().map_err(|error| error.to_string())?;
        if output.status.code() == Some(75) {
            std::thread::sleep(std::time::Duration::from_secs(5));
            continue;
        }
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).chars().take(2000).collect());
        }
        return serde_json::from_slice(&output.stdout).map_err(|_| "Thermal stage did not return a verified summary".into());
    }
    Err(BUSY.into())
}

pub(crate) fn cancel(workspace: &Path, run: &super::Snapshot) -> Result<(), String> {
    let key = run.inputs.get("workflowKey").and_then(Value::as_str)
        .filter(|key| key.len() == 32 && key.starts_with("thermal-") && key[8..].bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("Thermal workflow key is missing or invalid")?;
    let mut path = workspace.to_path_buf();
    for part in ["results", "research", key] {
        path.push(part);
        crate::agent_config::reject_link(&path)?;
        std::fs::create_dir_all(&path).map_err(|error| error.to_string())?;
    }
    let marker = path.join("cancelled");
    crate::agent_config::reject_link(&marker)?;
    std::fs::write(marker, b"Cancelled by the workflow host\n").map_err(|error| error.to_string())
}

fn materials_project_key(env: &Env, workspace: &Path) -> Result<Option<String>, String> {
    let project = workspace.join(".agents/agent.json");
    if project.is_file() {
        crate::agent_config::reject_link(&workspace.join(".agents"))?;
        crate::agent_config::reject_link(&project)?;
    }
    let restriction = if project.is_file() {
        serde_json::from_slice::<Value>(&std::fs::read(project).map_err(|e| e.to_string())?)
            .map_err(|_| "Invalid project agent settings")?
    } else { Value::Null };
    let profile = crate::agent_config::read(env)?;
    let Some(connectors) = profile["mcp"].as_object() else { return Ok(None); };
    for (name, connector) in connectors {
        if connector["enabled"] == false || restriction["connectors"].as_array()
            .is_some_and(|allowed| !allowed.iter().any(|allowed| allowed == name)) {
            continue;
        }
        let key = &connector["environment"]["MP_API_KEY"];
        if let Some(reference) = key.as_str().and_then(|key| key.strip_prefix("{env:"))
            .and_then(|key| key.strip_suffix('}')) {
            if let Some((_, value)) = crate::agent_config::secret_environment(env, key).unwrap_or_default().into_iter().next() {
                return Ok(Some(value));
            }
            if !reference.starts_with("OSD_SECRET_") {
                if let Ok(value) = std::env::var(reference) {
                    return Ok(Some(value));
                }
            }
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workflow::{expr, validation};

    #[test]
    fn thermal_definition_has_fixed_stage_operations_and_optional_experiment() {
        let brief: Brief = serde_json::from_value(json!({
            "query":"Thermal conductivity for new SiC polymorphs",
            "required_elements":["Si","C"],"formulas":["SiC"],
            "target":{"kind":"range","min":5,"max":15},"experiment":true
        })).unwrap();
        let graph = definition(brief, "request", "guide").unwrap();
        validation::definition(&graph).unwrap();
        let stage = |name: &str| graph.nodes.iter().find(|node| node.id() == name).unwrap();
        assert!(stage("literature").dependencies().is_empty());
        assert!(stage("data").dependencies().is_empty());
        assert!(stage("generate").dependencies().contains(&"literature-review".into()));
        assert!(stage("generate").dependencies().contains(&"data".into()));
        assert!(matches!(stage("evidence-join"), WorkflowNode::Template { .. }));
        assert!(matches!(stage("report"), WorkflowNode::Tool { .. }));
        assert!(STAGES.iter().all(|id| is_stage(stage(id))
            && !operations(&format!("{TOOL_PREFIX}{id}")).is_empty()));
        let WorkflowNode::IfElse { branches, .. } = stage("experiment-choice") else {
            panic!("Missing experiment choice");
        };
        for (requested, has_candidates) in [(true, true), (false, true), (true, false)] {
            let input = json!({"inputs":{"brief":{"experiment":requested}},
                               "nodes":{"compare":{"outputs":{"has_candidates":has_candidates}}}});
            assert_eq!(expr::eval_condition(&branches[0].condition, &input).unwrap(), requested && has_candidates);
        }
    }

    #[test]
    fn thermal_definition_rejects_over_budget_or_unphysical_briefs() {
        for (field, value) in [("generated_limit", json!(11)), ("transport_limit", json!(4)),
            ("temperature_k", json!(-1)), ("pressure_gpa", json!(2)), ("formulas", json!(["--input"]))] {
            let mut brief = json!({"query":"SiC","required_elements":["Si","C"],"target":{"kind":"point","value":10}});
            brief[field] = value;
            assert!(definition(serde_json::from_value(brief).unwrap(), "request", "guide").is_err());
        }
    }
}
