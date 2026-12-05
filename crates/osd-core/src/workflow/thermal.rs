//! Host-owned thermal workflow and its fixed scientific stage dispatcher.
use super::{validation, ArtifactReceipt, Definition, Evidence, ExecutionRequest, Handoff, HandoffStatus, WorkflowNode};
use crate::Env;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};

pub(crate) const TOOL_PREFIX: &str = "thermal_research_";
const STAGES: &[&str] = &["literature", "literature-formulas", "data", "generate", "relax", "stability",
    "conductivity", "compare", "experiment", "report"];
pub(crate) const BUSY: &str = "The previous thermal stage process is still running";
pub(crate) const REVIEW_TOOL: &str = "submit_review";

pub(crate) fn review_path(request: &ExecutionRequest) -> Option<&str> {
    if request.context["thermalResearch"] != true {
        return None;
    }
    let expert = match request.node_id.as_str() {
        "data-review" => "materials-data",
        "literature-review" => "literature-researcher",
        _ => return None,
    };
    let WorkflowNode::Agent { expert_id, output_contract, .. } = &request.node else {
        return None;
    };
    let [path] = output_contract.artifacts.as_slice() else { return None; };
    let key = request.context["inputs"]["workflowKey"].as_str()?;
    (expert_id == expert && path == &format!("results/research/{key}/{}.json", request.node_id))
        .then_some(path.as_str())
}

fn read_review_json(workspace: &Path, receipt: &ArtifactReceipt) -> Result<Value, String> {
    const LIMIT: u64 = 4 * 1024 * 1024;
    let mut bytes = Vec::new();
    std::fs::File::open(workspace.join(&receipt.path))
        .and_then(|file| file.take(LIMIT + 1).read_to_end(&mut bytes))
        .map_err(|_| format!("Cannot read {}", receipt.path))?;
    if bytes.len() as u64 > LIMIT {
        return Err(format!("{} exceeds the review size limit", receipt.path));
    }
    if hex_digest(&bytes) != receipt.sha256 {
        return Err(format!("Review artifact changed: {}", receipt.path));
    }
    let text = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    serde_json::from_slice(text).map_err(|error| format!("Invalid JSON in {}: {error}", receipt.path))
}

pub(crate) fn review_handoff(request: &ExecutionRequest) -> Result<(Handoff, ArtifactReceipt), String> {
    let path = review_path(request).ok_or("This assignment does not accept thermal review submissions")?;
    let workspace = &request.workspace_path;
    let receipt = validation::artifact(workspace, path)?;
    let review = read_review_json(workspace, &receipt)?;
    let mut evidence = vec![Evidence::Artifact {
        path: path.into(), description: "Submitted thermal review".into(),
    }];
    let mut inputs = Vec::new();
    for input in request.node.inputs() {
        let expected = request.input_receipts.iter().find(|receipt| receipt.path == input.path)
            .ok_or("Thermal review input receipt is missing")?;
        if validation::artifact(workspace, &input.path)? != *expected {
            return Err(format!("Thermal review input changed: {}", input.path));
        }
        inputs.push((input.path.as_str(), read_review_json(workspace, expected)?));
        evidence.push(Evidence::Artifact {
            path: input.path.clone(), description: input.description.clone(),
        });
    }
    let summary = if request.node_id == "data-review" {
        let data = inputs.iter().find(|(path, _)| path.ends_with("/data/summary.json"))
            .ok_or("Data review has no checked data summary")?;
        let known = data.1["known_formulas"].as_array()
            .or_else(|| data.1["formulas"].as_array())
            .ok_or("Data summary has no known_formulas array")?;
        let mut database_ids = HashSet::new();
        for key in ["references", "phase_references"] {
            if let Some(rows) = data.1[key].as_array() {
                for row in rows {
                    if let (Some(source), Some(id)) = (row["source"].as_str(), row["id"].as_str()) {
                        database_ids.insert((source.to_owned(), id.to_owned()));
                    }
                    if let Some(origins) = row["origins"].as_array() {
                        for origin in origins {
                            if let (Some(source), Some(id)) = (origin["source"].as_str(), origin["source_id"].as_str()) {
                                database_ids.insert((source.to_owned(), id.to_owned()));
                            }
                        }
                    }
                }
            }
        }
        for key in ["candidates", "database_candidates"] {
        if let Some(rows) = data.1[key].as_array() {
            for row in rows {
                if let (Some(source), Some(id)) = (row["source"].as_str(), row["source_id"].as_str()) {
                    database_ids.insert((source.to_owned(), id.to_owned()));
                }
                if let Some(origins) = row["origins"].as_array() {
                    for origin in origins {
                        if let (Some(source), Some(id)) = (origin["source"].as_str(), origin["source_id"].as_str()) {
                            database_ids.insert((source.to_owned(), id.to_owned()));
                        }
                    }
                }
            }
        }
        }
        let mut paper_ids = HashSet::new();
        for (path, literature) in &inputs {
            if path.ends_with("/literature/summary.json") || path.ends_with("/literature-formulas/summary.json") {
                if let Some(catalogues) = literature["catalogues"].as_array() {
                    for catalogue in catalogues {
                        if let Some(papers) = catalogue["papers"].as_array() {
                            paper_ids.extend(papers.iter().filter_map(|paper| paper["paper_id"].as_str().map(str::to_owned)));
                        }
                    }
                }
            }
        }
        let formulas = review["formulas"].as_array().ok_or("data-review.json requires a formulas array")?;
        let rationale = review["rationale"].as_object().ok_or("data-review.json requires a rationale object keyed by formula")?;
        let evidence = review["evidence"].as_object().ok_or("data-review.json requires an evidence object keyed by formula")?;
        let mut selected = HashSet::new();
        for value in formulas {
            let formula = value.as_str().filter(|formula| valid_formula(formula))
                .ok_or("data-review.json contains an invalid formula")?;
            if known.contains(value) {
                return Err(format!("data-review.json reuses a database formula: {formula}"));
            }
            if !selected.insert(formula) {
                return Err(format!("data-review.json contains a duplicate formula: {formula}"));
            }
            if rationale.get(formula).and_then(Value::as_str).is_none_or(|reason| reason.trim().is_empty()) {
                return Err(format!("data-review.json is missing a rationale for {formula}"));
            }
            let citations = evidence.get(formula).and_then(Value::as_array)
                .filter(|items| !items.is_empty())
                .ok_or_else(|| format!("data-review.json is missing evidence for {formula}"))?;
            for item in citations {
                let source = item["source"].as_str().filter(|source| !source.trim().is_empty())
                    .ok_or_else(|| format!("data-review.json contains invalid evidence for {formula}"))?;
                let id = item["id"].as_str().filter(|id| !id.trim().is_empty())
                    .ok_or_else(|| format!("data-review.json contains invalid evidence for {formula}"))?;
                let found = if source == "literature" {
                    paper_ids.contains(id)
                } else {
                    database_ids.contains(&(source.to_owned(), id.to_owned()))
                };
                if !found {
                    return Err(format!("data-review.json cites evidence absent from the checked inputs for {formula}"));
                }
            }
        }
        format!("Submitted the data review with {} selected formulas.", selected.len())
    } else {
        let coverage = review["status"].as_str().filter(|status| matches!(*status, "complete" | "partial"))
            .ok_or("literature-review.json requires status complete or partial")?;
        let mut expected = HashSet::new();
        for (_, input) in &inputs {
            for catalogue in input["catalogues"].as_array().ok_or("Literature summary has no catalogues array")? {
                for paper in catalogue["papers"].as_array().ok_or("Literature catalogue has no papers array")? {
                    expected.insert(paper["paper_id"].as_str().ok_or("Literature catalogue paper has no identity")?);
                }
            }
        }
        let papers = review["papers"].as_array().ok_or("literature-review.json requires a papers array")?;
        let mut reviewed = HashSet::new();
        let mut resolved = HashSet::new();
        for paper in papers {
            let id = paper["paper_id"].as_str().ok_or("A literature review paper has no paper_id")?;
            if !expected.contains(id) || !reviewed.insert(id) {
                return Err(format!("literature-review.json has an unknown or duplicate paper: {id}"));
            }
            match paper["status"].as_str() {
                Some("resolved") => { resolved.insert(id); }
                Some("unresolved") => {}
                _ => return Err(format!("Literature review paper {id} requires status resolved or unresolved")),
            }
        }
        if reviewed != expected {
            return Err("literature-review.json requires one row for every catalogued paper".into());
        }
        let structures = review["structures"].as_array().ok_or("literature-review.json requires a structures array")?;
        for structure in structures {
            let id = structure["paper_id"].as_str().filter(|id| resolved.contains(id))
                .ok_or("Each literature review structure must reference a resolved paper")?;
            let cif = structure["path"].as_str().filter(|path| path.to_ascii_lowercase().ends_with(".cif"))
                .ok_or("Each literature review structure requires a local CIF path")?;
            let file = validation::artifact(workspace, cif)?;
            if structure["sha256"].as_str().is_some_and(|hash| hash != file.sha256) {
                return Err(format!("Literature structure for {id} has changed: {cif}"));
            }
            if !evidence.iter().any(|item| matches!(item, Evidence::Artifact { path, .. } if path == cif)) {
                evidence.push(Evidence::Artifact { path: cif.into(), description: format!("Structure referenced by paper {id}") });
            }
        }
        format!("Submitted the literature review with {coverage} coverage and {} resolved papers out of {}.", resolved.len(), reviewed.len())
    };
    let limitations = review["limitations"].as_array().into_iter().flatten().filter_map(Value::as_str)
        .filter(|text| !text.trim().is_empty()).take(100)
        .map(|text| text.chars().take(1000).collect()).collect();
    let handoff = Handoff {
        protocol: "matscope.expert.result".into(), schema_version: 1, assignment_id: request.attempt_id.clone(),
        status: HandoffStatus::Complete, summary, evidence, artifacts: vec![path.into()], limitations,
    };
    validation::handoff(workspace, request, &handoff)?;
    Ok((handoff, receipt))
}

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
    #[serde(default = "ambient_temperature", alias = "temperature_K")]
    temperature_k: f64,
    #[serde(default, alias = "pressure_GPa")]
    pressure_gpa: f64,
    #[serde(default)]
    finite_temperature: bool,
    #[serde(default = "pool_limit")]
    known_limit: u8,
    #[serde(default = "phase_reference_limit")]
    phase_reference_limit: u16,
    #[serde(default = "pool_limit")]
    generated_limit: u8,
    #[serde(default = "transport_limit")]
    transport_limit: u8,
    #[serde(default = "transport_timeout_seconds")]
    transport_timeout_seconds: u32,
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
fn phase_reference_limit() -> u16 { u16::from(pool_limit()) }
fn transport_limit() -> u8 { 3 }
fn transport_timeout_seconds() -> u32 { 7200 }

fn valid_formula(formula: &str) -> bool {
    !formula.is_empty() && formula.len() <= 80
        && formula.as_bytes()[0].is_ascii_uppercase()
        && formula.bytes().all(|b| b.is_ascii_alphanumeric() || b"().".contains(&b))
}

fn normalize_subscripts(formula: &str) -> String {
    formula.chars().map(|ch| match ch {
        '₀'..='₉' => char::from_u32('0' as u32 + (ch as u32 - '₀' as u32)).unwrap(),
        _ => ch,
    }).collect()
}

fn valid_element(element: &str) -> bool {
    matches!(element.as_bytes(), [first] if first.is_ascii_uppercase())
        || matches!(element.as_bytes(), [first, second] if first.is_ascii_uppercase() && second.is_ascii_lowercase())
}

pub(crate) fn definition(
    mut brief: Brief,
    admission_key: &str,
    guide_sha256: &str,
) -> Result<Definition, String> {
    for formula in brief.formulas.iter_mut().chain(&mut brief.reference_formulas) {
        *formula = normalize_subscripts(formula);
    }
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
        || brief.known_limit > 10
        || !(1..=500).contains(&brief.phase_reference_limit)
        || !(1..=86400).contains(&brief.transport_timeout_seconds)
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
        "goal":format!("Read the checked catalogues, formula_evidence and full-text paths. A chemical name or structure-family lead requires a composition and phase check against the paper or a verified CIF. Write {} as JSON with status complete or partial, a papers array with one row per paper_id and status resolved or unresolved, and a structures array of actual local CIF paths as {{paper_id,path}}. Resolve a paper only with evidence that rules out a relevant reported crystal structure or identifies comparable structures. Document relevant limitations. A search result or model memory alone does not resolve a suspected structure. Optionally record verified thermal_benchmarks as {{paper_id,formula,property,evidence_type,temperature_K,conductivity_W_mK,source_unit,start,end}}. Use property lattice, evidence_type measured or calculated, and exact Unicode character offsets in the same full-text passage for the formula, temperature in K, and lattice conductivity value in the cited SI unit. Omit unverifiable benchmarks or total conductivity. Return a complete assignment once the review file exists, even when the review documents partial coverage.",path("literature-review.json")),
        "inputs":[{"path":path("literature/summary.json"),"description":"Topic search and full-text receipts"},
                  {"path":path("literature-formulas/summary.json"),"description":"Composition-specific searches and full text"}],
        "outputContract":{"artifacts":[path("literature-review.json")],"requireEvidence":true}
    });
    let mut nodes = vec![
        stage("literature", &[]),
        stage("data", &[]),
        stage("literature-formulas", &["data"]),
        review,
    ];
    let mut generate_dependencies = vec!["literature", "data", "literature-formulas", "literature-review"];
    if brief.formulas.is_empty() {
        nodes.push(json!({
            "kind":"agent", "id":"data-review", "dependsOn":["data","literature","literature-formulas"],
            "expertId":"materials-data", "model":{"kind":"inherit-expert"},
            "goal":format!("Review the checked database structures, known_formulas, competing phase receipts and literature evidence. Propose plausible NEW generation compositions using chemical and thermal-conductivity reasoning; do not copy any formula in known_formulas. Each proposed formula must contain all required elements, obey exclusions, and include a non-empty rationale plus evidence entries {{source,id}} referring to the checked database or literature inputs. A literature-reported formula is allowed when it is absent from known_formulas, but keep that evidence explicit. Write {} with formulas, rationale and evidence objects. Return a complete assignment when the review file exists, even if no composition was selected.",path("data-review.json")),
            "inputs":[{"path":path("data/summary.json"),"description":"Known database formulas, structures and competitive phases with coverage"},
                      {"path":path("literature/summary.json"),"description":"Topic literature evidence"},
                      {"path":path("literature-formulas/summary.json"),"description":"Thermal-conductivity literature evidence for known compositions"}],
            "outputContract":{"artifacts":[path("data-review.json")],"requireEvidence":true}
        }));
        generate_dependencies.push("data-review");
    }
    nodes.extend([
        stage("generate", &generate_dependencies),
        stage("relax", &["data", "generate"]),
        stage("stability", &["relax", "data"]),
        stage("conductivity", &["stability"]),
        stage("compare", &["conductivity"]),
    ]);
    let report_dependency = if brief.experiment {
        let choice = json!({
            "kind":"if_else","id":"experiment-choice","dependsOn":["compare"],
            "branches":[{"id":"plan","label":"Plan validation","condition":"inputs.brief.experiment == true && nodes.compare.outputs.has_candidates == true"}],
            "defaultBranchId":"skip"
        });
        let expert = json!({
            "kind":"agent", "id":"experiment-expert", "dependsOn":["compare","experiment-choice","literature"],
            "when":{"sourceNode":"experiment-choice","branchId":"plan"},
            "expertId":"experiment-planner", "model":{"kind":"inherit-expert"}, "skills":["synthesis-planning"], "onError":"continue",
            "goal":format!("Draft preparation and validation plans for the generated shortlist. Write {} as JSON with a plans array of {{candidate_id,plan,evidence}}; plan and evidence are paths to real workspace JSON files using the synthesis-planning contract. Record unsupported conditions explicitly. Return a complete assignment if the review file exists, even when its plans carry unresolved conditions.",path("experiment-drafts.json")),
            "inputs":[{"path":path("compare/summary.json"),"description":"Validated generated shortlist"},
                      {"path":path("literature/summary.json"),"description":"Located literature evidence"}],
            "outputContract":{"artifacts":[path("experiment-drafts.json")],"requireEvidence":true}
        });
        let join = json!({
            "kind":"template","id":"evidence-join","dependsOn":["compare","experiment"],
            "template":"join","joinMode":"any_settled"
        });
        nodes.extend([choice, expert, stage("experiment", &["compare", "experiment-expert"]), join]);
        "evidence-join"
    } else {
        "compare"
    };
    nodes.push(stage("report", &[report_dependency]));
    serde_json::from_value(json!({
        "schemaVersion":2,"title":"Thermal conductivity materials research","goal":brief.query,
        "inputsSchema":[{"key":"brief","label":"Research brief","fieldType":"json","required":true}],
        "defaultInputs":{"workflowKey":workflow_key,"guideSha256":guide_sha256,
            "brief":{"query":brief.query,"required_elements":brief.required_elements,"excluded_elements":brief.excluded_elements,
                "formulas":brief.formulas,"reference_formulas":brief.reference_formulas,"target":target,
                "temperature_K":brief.temperature_k,"pressure_GPa":brief.pressure_gpa,"finite_temperature":brief.finite_temperature,
                "known_limit":brief.known_limit,"generated_limit":brief.generated_limit,"transport_limit":brief.transport_limit,
                "phase_reference_limit":brief.phase_reference_limit,"transport_timeout_seconds":brief.transport_timeout_seconds,
                "experiment":brief.experiment,"report_language":brief.report_language,
                "report_archive":brief.report_archive}},
        "nodes":nodes,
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
        "generate" => &["crystal-generation/generate-crystals", "crystal-generation/validate-cif", "materials-search/search-materials", "materials-novelty/check-novelty"],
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

fn stage_command(workspace: &Path, runner: &Path, stage: &str, key: &str) -> Result<Command, String> {
    let venv = workspace.join(".venv").canonicalize().map_err(|_| "Install the required scientific packages in the project environment")?;
    if !venv.starts_with(workspace) {
        return Err("Project scientific environment must stay inside this workspace".into());
    }
    let python = venv.join(if cfg!(windows) { "Scripts/python.exe" } else { "bin/python" });
    #[cfg(windows)]
    let (python, runner, workspace) = {
        use crate::artifact_file::native_path;
        // Python uses the executable path to locate site-packages. A verbatim
        // prefix breaks libraries that append a path containing forward slashes.
        (native_path(&python), native_path(runner), native_path(workspace))
    };
    let mut command = Command::new(python);
    command.arg("-B").arg(runner).args([stage, key])
        .current_dir(&workspace).env("SCIMESH_WORKSPACE_ROOT", &workspace)
        .env("PYTHONUTF8", "1").env("PYTHONDONTWRITEBYTECODE", "1")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    Ok(command)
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
    let mut command = stage_command(workspace, &runner, stage, key)?;
    for (key, _) in std::env::vars_os() {
        let name = key.to_string_lossy().to_ascii_uppercase();
        if ["KEY", "SECRET", "PASSWORD", "TOKEN", "CREDENTIAL", "AUTH"].iter().any(|word| name.contains(word))
            || name.starts_with("SCIMESH_") && name != "SCIMESH_WORKSPACE_ROOT"
            || name.starts_with("OPENSCIENCE_") || name.starts_with("OSD_")
            || matches!(name.as_str(), "PYTHONPATH" | "PYTHONHOME" | "MP_API") {
            command.env_remove(&key);
        }
    }
    if stage == "data" {
        match materials_project_key(env, workspace)? {
            Ok(secret) => { command.env("MP_API_KEY", secret); }
            Err(reason) => { command.env("SCIMESH_MP_UNAVAILABLE", reason); }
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

fn materials_project_key(env: &Env, workspace: &Path) -> Result<Result<String, &'static str>, String> {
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
    Ok(resolve_materials_project_key(&profile, &restriction, |key| {
        crate::agent_config::secret_environment(env, key).ok()?.into_iter().next().map(|(_, value)| value)
    }))
}

fn resolve_materials_project_key(
    profile: &Value,
    restriction: &Value,
    resolve_secret: impl FnOnce(&Value) -> Option<String>,
) -> Result<String, &'static str> {
    const CONNECTOR: &str = "materials-project";
    let connector = &profile["mcp"][CONNECTOR];
    if connector.is_null() {
        return Err("connector_missing");
    }
    if connector["enabled"] == false {
        return Err("connector_disabled");
    }
    if restriction["connectors"].as_array()
        .is_some_and(|allowed| !allowed.iter().any(|name| name == CONNECTOR)) {
        return Err("connector_not_allowed");
    }
    let key = &connector["environment"]["MP_API_KEY"];
    let Some(reference) = key.as_str().and_then(|key| key.strip_prefix("{env:"))
        .and_then(|key| key.strip_suffix('}')).filter(|key| !key.is_empty()) else {
        return Err("credential_missing");
    };
    let secret = if reference.starts_with("OSD_SECRET_") {
        resolve_secret(key)
    } else {
        std::env::var(reference).ok()
    };
    secret.filter(|secret| !secret.trim().is_empty()).ok_or("credential_unavailable")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workflow::{expr, validation};

    #[cfg(windows)]
    #[test]
    fn thermal_stage_uses_native_paths_after_canonicalization() {
        let directory = std::env::temp_dir().join(super::super::id("matscope 凸包 test").unwrap());
        std::fs::create_dir_all(directory.join(".venv")).unwrap();
        let workspace = directory.canonicalize().unwrap();
        let runner = workspace.join("research_workflow.py");
        let command = stage_command(&workspace, &runner, "stability", "fixture").unwrap();
        std::fs::remove_dir(directory.join(".venv")).unwrap();
        std::fs::remove_dir(&directory).unwrap();

        use crate::artifact_file::native_path;
        assert_eq!(command.get_program(), std::ffi::OsStr::new(&native_path(&workspace.join(r".venv\Scripts\python.exe"))));
        assert_eq!(command.get_args().nth(1), Some(std::ffi::OsStr::new(&native_path(&runner))));
        assert_eq!(command.get_current_dir(), Some(Path::new(&native_path(&workspace))));
    }

    #[test]
    fn materials_project_uses_only_the_permitted_connector_credential() {
        let mut profile = json!({"mcp": {
            "materials-project": {"environment": {"MP_API_KEY": "{env:OSD_SECRET_fixture}"}},
            "other": {"environment": {"MP_API_KEY": "{env:OSD_SECRET_other}"}}
        }});
        let no_restriction = Value::Null;
        assert_eq!(resolve_materials_project_key(&profile, &no_restriction, |reference| {
            assert_eq!(reference, "{env:OSD_SECRET_fixture}");
            Some("synthetic-mp-key".into())
        }), Ok("synthetic-mp-key".into()));
        assert_eq!(resolve_materials_project_key(&profile, &no_restriction, |_| None), Err("credential_unavailable"));
        let restriction = json!({"connectors":["other"]});
        assert_eq!(resolve_materials_project_key(&profile, &restriction, |_| panic!()), Err("connector_not_allowed"));
        let mut missing_key = profile.clone();
        missing_key["mcp"]["materials-project"]["environment"] = Value::Null;
        assert_eq!(resolve_materials_project_key(&missing_key, &no_restriction, |_| panic!()), Err("credential_missing"));
        profile["mcp"]["materials-project"]["enabled"] = json!(false);
        assert_eq!(resolve_materials_project_key(&profile, &no_restriction, |_| panic!()), Err("connector_disabled"));
        profile["mcp"]["materials-project"] = Value::Null;
        assert_eq!(resolve_materials_project_key(&profile, &no_restriction, |_| panic!()), Err("connector_missing"));
    }

    #[test]
    fn thermal_definition_includes_only_the_requested_work() {
        for (formulas, experiment, count) in [
            (json!(["SiC"]), false, 10), (json!([]), false, 11),
            (json!(["SiC"]), true, 14), (json!([]), true, 15),
        ] {
            let brief: Brief = serde_json::from_value(json!({
                "query":"Thermal conductivity for new SiC polymorphs",
                "required_elements":["Si","C"],"formulas":formulas.clone(),"reference_formulas":["SiC"],
                "target":{"kind":"range","min":5,"max":15},"experiment":experiment
            })).unwrap();
            let graph = definition(brief, "request", "guide").unwrap();
            validation::definition(&graph).unwrap();
            assert_eq!(graph.nodes.len(), count);
            let node = |name: &str| graph.nodes.iter().find(|node| node.id() == name);
            assert!(node("literature").unwrap().dependencies().is_empty());
            assert!(node("data").unwrap().dependencies().is_empty());
            assert_eq!(node("literature-formulas").unwrap().dependencies(), ["data"]);
            let discover_formulas = formulas.as_array().unwrap().is_empty();
            assert_eq!(node("data-review").is_some(), discover_formulas);
            let dependencies = node("generate").unwrap().dependencies();
            assert!(dependencies.contains(&"literature-review".into()));
            assert!(dependencies.contains(&"data".into()));
            assert_eq!(dependencies.contains(&"data-review".into()), discover_formulas);
            for id in STAGES {
                if *id == "experiment" && !experiment {
                    assert!(node(id).is_none());
                } else {
                    assert!(is_stage(node(id).unwrap()));
                    assert!(!operations(&format!("{TOOL_PREFIX}{id}")).is_empty());
                }
            }
            assert_eq!(node("experiment-choice").is_some(), experiment);
            assert_eq!(node("experiment-expert").is_some(), experiment);
            assert_eq!(node("evidence-join").is_some_and(WorkflowNode::is_any_settled_join), experiment);
            assert_eq!(node("report").unwrap().dependencies(),
                       [if experiment { "evidence-join" } else { "compare" }]);
            if let Some(WorkflowNode::IfElse { branches, .. }) = node("experiment-choice") {
                for has_candidates in [true, false] {
                    let input = json!({"inputs":{"brief":{"experiment":true}},
                                       "nodes":{"compare":{"outputs":{"has_candidates":has_candidates}}}});
                    assert_eq!(expr::eval_condition(&branches[0].condition, &input).unwrap(), has_candidates);
                }
            }
        }
    }

    #[test]
    fn thermal_definition_rejects_over_budget_or_unphysical_briefs() {
        for (field, value) in [("generated_limit", json!(11)), ("transport_limit", json!(4)),
            ("known_limit", json!(11)), ("phase_reference_limit", json!(501)),
            ("transport_timeout_seconds", json!(0)), ("transport_timeout_seconds", json!(86401)),
            ("temperature_k", json!(-1)), ("pressure_gpa", json!(2)),
            ("formulas", json!(["--input"]))] {
            let mut brief = json!({"query":"SiC","required_elements":["Si","C"],"target":{"kind":"point","value":10}});
            brief[field] = value;
            assert!(definition(serde_json::from_value(brief).unwrap(), "request", "guide").is_err());
        }
    }

    #[test]
    fn thermal_definition_preserves_the_default_and_an_explicit_reference_budget() {
        let mut brief = json!({"query":"SiC", "required_elements":["Si","C"], "target":{"kind":"point","value":10}});
        for expected in [10, 30] {
            if expected > 10 {
                brief["phase_reference_limit"] = json!(expected);
                brief["transport_timeout_seconds"] = json!(9000);
            }
            let graph = definition(serde_json::from_value(brief.clone()).unwrap(), "request", "guide").unwrap();
            assert_eq!(graph.default_inputs["brief"]["phase_reference_limit"], json!(expected));
            assert_eq!(graph.default_inputs["brief"]["known_limit"], json!(10));
            assert_eq!(graph.default_inputs["brief"]["generated_limit"], json!(10));
            assert_eq!(graph.default_inputs["brief"]["transport_timeout_seconds"],
                       json!(if expected > 10 { 9000 } else { 7200 }));
        }
    }

    #[test]
    fn thermal_definition_normalizes_unicode_subscripts_in_formulas() {
        let brief = serde_json::from_value(json!({
            "query":"Thermal conductivity of silver chalcogenides", "required_elements":["Ag"],
            "formulas":["Ag₈SnSe₆", "Te₂AgSb"], "reference_formulas":["AgBiSe₂"],
            "target":{"kind":"point","value":1}
        })).unwrap();
        let graph = definition(brief, "request", "guide").unwrap();
        assert_eq!(graph.default_inputs["brief"]["formulas"], json!(["Ag8SnSe6", "Te2AgSb"]));
        assert_eq!(graph.default_inputs["brief"]["reference_formulas"], json!(["AgBiSe2"]));
    }
}
