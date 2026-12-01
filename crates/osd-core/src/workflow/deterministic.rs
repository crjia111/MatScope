//! Host-managed deterministic workflow node execution (`template`, `if_else`,
//! `code`, `http`, `tool`, `human_gate`, `loop`, `subworkflow`).

use super::expr;
use super::types::*;
use super::validation;
use crate::Env;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::net::{IpAddr, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

const MAX_OUTPUT_BYTES: usize = 262_144;

/// Per-run capability lease key for deterministic permission-gated nodes.
/// Returns `None` for `human_gate`, which must always require explicit review.
pub fn lease_key_for_node(node: &WorkflowNode) -> Option<String> {
    match node {
        WorkflowNode::Code { language, .. } => {
            let lang = match language {
                CodeLanguage::Python => "python",
                CodeLanguage::R => "r",
                CodeLanguage::Shell => "shell",
            };
            Some(format!("workflow.code.{lang}"))
        }
        WorkflowNode::Http { method, .. } => {
            let method_str = format!("{method:?}").to_uppercase();
            Some(format!("workflow.http.{method_str}"))
        }
        WorkflowNode::Tool {
            server_id,
            tool_name,
            ..
        } => Some(format!("workflow.tool.{server_id}/{tool_name}")),
        _ => None,
    }
}

pub fn continue_on_error_outcome(
    attempt_id: &str,
    error: &str,
) -> (Handoff, Value, Vec<ArtifactReceipt>) {
    let trimmed = error.chars().take(4000).collect::<String>();
    let handoff = Handoff {
        protocol: "matscope.expert.result".into(),
        schema_version: 1,
        assignment_id: attempt_id.to_string(),
        status: HandoffStatus::Complete,
        summary: format!("Step recovered via onError=continue: {trimmed}"),
        evidence: Vec::new(),
        artifacts: Vec::new(),
        limitations: vec![trimmed.clone()],
    };
    (
        handoff,
        json!({ "ok": false, "error": trimmed }),
        Vec::new(),
    )
}

struct PooledMcpProcess {
    child: Child,
    stdin: ChildStdin,
    reader: BufReader<ChildStdout>,
    next_id: u64,
}

/// Reusable local stdio MCP child process pool scoped to a loop or subgraph run.
#[derive(Default)]
pub struct McpSessionPool {
    processes: HashMap<String, PooledMcpProcess>,
}

impl Drop for McpSessionPool {
    fn drop(&mut self) {
        for (_, mut entry) in self.processes.drain() {
            let _ = entry.child.kill();
            let _ = entry.child.wait();
        }
    }
}

fn send_jsonrpc_line(stdin: &mut ChildStdin, msg: Value) -> Result<(), String> {
    let line = serde_json::to_string(&msg).map_err(|e| e.to_string())?;
    stdin
        .write_all(line.as_bytes())
        .and_then(|()| stdin.write_all(b"\n"))
        .and_then(|()| stdin.flush())
        .map_err(|e| e.to_string())
}

fn read_jsonrpc_response(
    reader: &mut BufReader<ChildStdout>,
    id: u64,
) -> Result<Value, String> {
    let mut line = String::new();
    for _ in 0..128 {
        line.clear();
        let n = reader.read_line(&mut line).map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("MCP server closed stream before responding".into());
        }
        if let Ok(v) = serde_json::from_str::<Value>(line.trim()) {
            if v.get("id").and_then(Value::as_u64) == Some(id) {
                return Ok(v);
            }
        }
    }
    Err("MCP server did not answer matching JSON-RPC request".into())
}

pub fn approval_requirement(
    node: &WorkflowNode,
    ctx: &Value,
) -> Result<Option<PendingApproval>, String> {
    let request_id = super::store::id("approval")?;
    match node {
        WorkflowNode::Code {
            language,
            script_path,
            output_contract,
            ..
        } => {
            let lang = match language {
                CodeLanguage::Python => "python",
                CodeLanguage::R => "r",
                CodeLanguage::Shell => "shell",
            };
            let mut resources = Vec::new();
            if let Some(p) = script_path {
                resources.push(format!("script:{p}"));
            } else {
                resources.push(format!("inline:{lang}"));
            }
            for artifact in &output_contract.artifacts {
                resources.push(format!("output:{artifact}"));
            }
            Ok(Some(PendingApproval {
                request_id,
                action: format!("workflow.code.{lang}"),
                resources,
                kind: ApprovalKind::Permission,
                prompt: None,
                form_fields: Vec::new(),
            }))
        }
        WorkflowNode::Http { method, url, .. } => {
            let rendered_url = expr::render_template(url, ctx)?;
            let method_str = format!("{method:?}").to_uppercase();
            Ok(Some(PendingApproval {
                request_id,
                action: format!("workflow.http.{method_str}"),
                resources: vec![format!("{method_str} {rendered_url}")],
                kind: ApprovalKind::Permission,
                prompt: None,
                form_fields: Vec::new(),
            }))
        }
        WorkflowNode::Tool {
            server_id,
            tool_name,
            ..
        } => Ok(Some(PendingApproval {
            request_id,
            action: "workflow.tool".into(),
            resources: if super::thermal::is_stage(node) {
                super::thermal::operations(tool_name)
            } else {
                vec![format!("{server_id}/{tool_name}")]
            },
            kind: ApprovalKind::Permission,
            prompt: None,
            form_fields: Vec::new(),
        })),
        WorkflowNode::HumanGate {
            prompt,
            review_artifacts,
            form_fields,
            ..
        } => {
            let rendered_prompt = expr::render_template(prompt, ctx)?;
            Ok(Some(PendingApproval {
                request_id,
                action: "workflow.human_gate".into(),
                resources: review_artifacts.clone(),
                kind: ApprovalKind::HumanGate,
                prompt: Some(rendered_prompt),
                form_fields: form_fields.clone(),
            }))
        }
        _ => Ok(None),
    }
}

pub fn execute_inline(
    node: &WorkflowNode,
    attempt_id: &str,
    ctx: &Value,
) -> Result<(Handoff, Option<Value>, Option<String>), String> {
    match node {
        WorkflowNode::Template {
            template: TemplateKind::Jinja,
            source: Some(src),
            ..
        } => {
            let rendered = expr::render_template(src, ctx)?;
            let summary = truncate_summary(&rendered);
            let handoff = Handoff {
                protocol: "matscope.expert.result".into(),
                schema_version: 1,
                assignment_id: attempt_id.to_string(),
                status: HandoffStatus::Complete,
                summary,
                evidence: Vec::new(),
                artifacts: Vec::new(),
                limitations: Vec::new(),
            };
            Ok((handoff, Some(json!({ "text": rendered })), None))
        }
        WorkflowNode::Template {
            template: TemplateKind::JsonExtract,
            source: Some(src),
            ..
        } => {
            let trimmed = src.trim();
            let extracted = if trimmed.starts_with('{') || trimmed.starts_with('[') {
                let parsed: Value = serde_json::from_str(trimmed)
                    .map_err(|e| format!("Invalid JSON template: {e}"))?;
                expr::render_json_value(&parsed, ctx)?
            } else if let Some(found) = expr::resolve_path(ctx, trimmed) {
                found
            } else {
                expr::eval_expr_value(trimmed, ctx)?
            };
            let summary = truncate_summary(
                &serde_json::to_string_pretty(&extracted).unwrap_or_else(|_| "null".into()),
            );
            let handoff = Handoff {
                protocol: "matscope.expert.result".into(),
                schema_version: 1,
                assignment_id: attempt_id.to_string(),
                status: HandoffStatus::Complete,
                summary,
                evidence: Vec::new(),
                artifacts: Vec::new(),
                limitations: Vec::new(),
            };
            Ok((handoff, Some(json!({ "value": extracted })), None))
        }
        WorkflowNode::IfElse {
            branches,
            default_branch_id,
            ..
        } => {
            let mut chosen_id = default_branch_id.clone();
            let mut chosen_label = "Default".to_string();
            for branch in branches {
                if expr::eval_condition(&branch.condition, ctx)? {
                    chosen_id = branch.id.clone();
                    chosen_label = branch.label.clone();
                    break;
                }
            }
            let handoff = Handoff {
                protocol: "matscope.expert.result".into(),
                schema_version: 1,
                assignment_id: attempt_id.to_string(),
                status: HandoffStatus::Complete,
                summary: format!("Selected branch '{chosen_id}' ({chosen_label})"),
                evidence: Vec::new(),
                artifacts: Vec::new(),
                limitations: Vec::new(),
            };
            Ok((
                handoff,
                Some(json!({ "branch": chosen_id, "label": chosen_label })),
                Some(chosen_id),
            ))
        }
        _ => Err("Node is not an inline deterministic template or branch".into()),
    }
}

pub fn execute_async_node(
    workspace: &Path,
    env: Option<&Env>,
    node: &WorkflowNode,
    attempt_id: &str,
    ctx: &Value,
) -> Result<(Handoff, Option<Value>, Vec<ArtifactReceipt>), String> {
    let mut pool = McpSessionPool::default();
    execute_async_node_with_pool(workspace, env, node, attempt_id, ctx, Some(&mut pool))
}

pub fn execute_async_node_with_pool(
    workspace: &Path,
    env: Option<&Env>,
    node: &WorkflowNode,
    attempt_id: &str,
    ctx: &Value,
    mut pool: Option<&mut McpSessionPool>,
) -> Result<(Handoff, Option<Value>, Vec<ArtifactReceipt>), String> {
    let max_retries = node
        .retry_policy()
        .map_or(0, |p| p.max_retries.min(3));
    let backoff_ms = node
        .retry_policy()
        .map_or(1000, |p| p.backoff_ms.clamp(100, 10_000));

    let mut attempt = 0u32;
    loop {
        let res = match node {
            WorkflowNode::Code {
                language,
                script,
                script_path,
                args,
                output_contract,
                timeout_sec,
                ..
            } => execute_code(
                workspace,
                *language,
                script.as_deref(),
                script_path.as_deref(),
                args,
                output_contract,
                timeout_sec.unwrap_or(120),
                attempt_id,
                ctx,
            ),
            WorkflowNode::Http {
                method,
                url,
                headers,
                query,
                body,
                extract_json_path,
                timeout_sec,
                output_contract,
                ..
            } => execute_http(
                workspace,
                *method,
                url,
                headers,
                query,
                body.as_ref(),
                extract_json_path.as_deref(),
                timeout_sec.unwrap_or(30),
                output_contract,
                attempt_id,
                ctx,
            ),
            WorkflowNode::Tool {
                server_id,
                tool_name,
                arguments,
                output_contract,
                ..
            } => execute_tool(
                workspace,
                env,
                server_id,
                tool_name,
                arguments,
                output_contract,
                attempt_id,
                ctx,
                pool.as_deref_mut(),
            ),
            _ => Err("Unsupported deterministic async node".into()),
        };
        match res {
            Ok(val) => return Ok(val),
            Err(err) => {
                if attempt < max_retries {
                    attempt += 1;
                    std::thread::sleep(Duration::from_millis(backoff_ms.saturating_mul(u64::from(attempt))));
                    continue;
                }
                if node.on_error() == ErrorBehavior::Continue {
                    let (h, o, rs) = continue_on_error_outcome(attempt_id, &err);
                    return Ok((h, Some(o), rs));
                }
                return Err(err);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn execute_code(
    workspace: &Path,
    language: CodeLanguage,
    script: Option<&str>,
    script_path: Option<&str>,
    args: &[String],
    output_contract: &OutputContract,
    timeout_sec: u64,
    attempt_id: &str,
    ctx: &Value,
) -> Result<(Handoff, Option<Value>, Vec<ArtifactReceipt>), String> {
    let tmp_dir = super::store::state_directory(workspace)?.join("workflow-tmp");
    super::store::reject_state_link(&tmp_dir)?;
    std::fs::create_dir_all(&tmp_dir).map_err(|e| e.to_string())?;
    let inputs_file = tmp_dir.join(format!("{attempt_id}-inputs.json"));
    let output_file = tmp_dir.join(format!("{attempt_id}-output.json"));
    std::fs::write(
        &inputs_file,
        serde_json::to_vec(ctx).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;

    let mut inline_script_file: Option<PathBuf> = None;
    let target_script = if let Some(rel) = script_path {
        validation::relative_path(rel)?;
        let resolved = workspace
            .join(rel)
            .canonicalize()
            .map_err(|_| format!("Code node script not found: {rel}"))?;
        if !resolved.starts_with(workspace) || !resolved.is_file() {
            return Err("Code node script escapes the workspace".into());
        }
        resolved
    } else if let Some(code) = script {
        let ext = match language {
            CodeLanguage::Python => "py",
            CodeLanguage::R => "R",
            CodeLanguage::Shell => if cfg!(windows) { "ps1" } else { "sh" },
        };
        let path = tmp_dir.join(format!("{attempt_id}-script.{ext}"));
        std::fs::write(&path, code).map_err(|e| e.to_string())?;
        inline_script_file = Some(path.clone());
        path
    } else {
        return Err("Code node has neither script nor scriptPath".into());
    };

    let mut rendered_args = Vec::with_capacity(args.len());
    for arg in args {
        rendered_args.push(expr::render_template(arg, ctx)?);
    }

    let mut cmd = match language {
        CodeLanguage::Python => {
            let bin = if cfg!(windows) { "python" } else { "python3" };
            let mut c = Command::new(bin);
            c.arg(&target_script);
            c
        }
        CodeLanguage::R => {
            let mut c = Command::new("Rscript");
            c.arg(&target_script);
            c
        }
        CodeLanguage::Shell => {
            if cfg!(windows) {
                let mut c = Command::new("powershell");
                c.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
                    .arg(&target_script);
                c
            } else {
                let mut c = Command::new("sh");
                c.arg(&target_script);
                c
            }
        }
    };
    cmd.args(&rendered_args)
        .current_dir(workspace)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("SCIMESH_WORKSPACE", workspace)
        .env("SCIMESH_INPUTS_JSON", &inputs_file)
        .env("SCIMESH_OUTPUT_JSON", &output_file)
        .env("PYTHONUTF8", "1");

    // Strip host credentials and gateway pointers before running user/agent scripts.
    for (k, _) in std::env::vars() {
        if k.starts_with("OPENSCIENCE_") || k.starts_with("OSD_") {
            cmd.env_remove(&k);
        }
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to start code node runtime: {e}"))?;
    let deadline = Instant::now() + Duration::from_secs(timeout_sec);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    cleanup_temp(&inputs_file, &output_file, inline_script_file.as_deref());
                    return Err(format!("Code node timed out after {timeout_sec}s"));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => {
                cleanup_temp(&inputs_file, &output_file, inline_script_file.as_deref());
                return Err(format!("Failed waiting for code node: {e}"));
            }
        }
    };

    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();

    let structured_output = if output_file.is_file() {
        let bytes = std::fs::read(&output_file).unwrap_or_default();
        if bytes.len() <= MAX_OUTPUT_BYTES {
            serde_json::from_slice::<Value>(&bytes).ok()
        } else {
            None
        }
    } else {
        None
    };

    cleanup_temp(&inputs_file, &output_file, inline_script_file.as_deref());

    if !status.success() {
        let err_snippet: String = stderr.chars().take(1500).collect();
        return Err(format!(
            "Code node exited with status {:?}: {}",
            status.code(),
            if err_snippet.trim().is_empty() {
                stdout.chars().take(1500).collect::<String>()
            } else {
                err_snippet
            }
        ));
    }

    let mut receipts = Vec::new();
    let mut artifact_paths = Vec::new();
    for path in &output_contract.artifacts {
        let receipt = validation::artifact(workspace, path)?;
        artifact_paths.push(receipt.path.clone());
        receipts.push(receipt);
    }

    let outputs = structured_output.unwrap_or_else(|| {
        // If stdout is valid JSON object/array, expose it under `data`; always include stdout/exitCode.
        let parsed_stdout = serde_json::from_str::<Value>(stdout.trim()).ok();
        json!({
            "exitCode": status.code().unwrap_or(0),
            "stdout": stdout.chars().take(32_000).collect::<String>(),
            "stderr": stderr.chars().take(8_000).collect::<String>(),
            "data": parsed_stdout
        })
    });
    let summary_text = if stdout.trim().is_empty() {
        serde_json::to_string_pretty(&outputs).unwrap_or_else(|_| "Code executed".into())
    } else {
        stdout
    };
    let handoff = Handoff {
        protocol: "matscope.expert.result".into(),
        schema_version: 1,
        assignment_id: attempt_id.to_string(),
        status: HandoffStatus::Complete,
        summary: truncate_summary(&summary_text),
        evidence: artifact_paths
            .iter()
            .map(|path| Evidence::Artifact {
                path: path.clone(),
                description: "Verified output produced by deterministic code node".into(),
            })
            .collect(),
        artifacts: artifact_paths,
        limitations: Vec::new(),
    };
    Ok((handoff, Some(outputs), receipts))
}

fn cleanup_temp(inputs: &Path, outputs: &Path, script: Option<&Path>) {
    let _ = std::fs::remove_file(inputs);
    let _ = std::fs::remove_file(outputs);
    if let Some(s) = script {
        let _ = std::fs::remove_file(s);
    }
}

#[allow(clippy::too_many_arguments)]
fn execute_http(
    workspace: &Path,
    method: HttpMethod,
    url: &str,
    headers: &std::collections::BTreeMap<String, String>,
    query: &std::collections::BTreeMap<String, String>,
    body: Option<&Value>,
    extract_json_path: Option<&str>,
    timeout_sec: u64,
    output_contract: &OutputContract,
    attempt_id: &str,
    ctx: &Value,
) -> Result<(Handoff, Option<Value>, Vec<ArtifactReceipt>), String> {
    let rendered_url = expr::render_template(url, ctx)?;
    let mut parsed = reqwest::Url::parse(&rendered_url)
        .map_err(|_| "HTTP node produced an invalid URL".to_string())?;
    if !matches!(parsed.scheme(), "https" | "http")
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err("HTTP node URL must use http/https without embedded credentials".into());
    }
    if !std::env::var("SCIMESH_ALLOW_LOCAL_HTTP").is_ok_and(|v| v == "1") {
        check_ssrf(&parsed)?;
    }

    if !query.is_empty() {
        let mut pairs = parsed.query_pairs_mut();
        for (k, v) in query {
            pairs.append_pair(k, &expr::render_template(v, ctx)?);
        }
    }

    let req_method = match method {
        HttpMethod::Get => reqwest::Method::GET,
        HttpMethod::Post => reqwest::Method::POST,
        HttpMethod::Put => reqwest::Method::PUT,
        HttpMethod::Patch => reqwest::Method::PATCH,
        HttpMethod::Delete => reqwest::Method::DELETE,
    };

    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(timeout_sec))
        .build()
        .map_err(|e| format!("Cannot build HTTP client: {e}"))?;
    let mut req = client.request(req_method, parsed.clone());
    for (k, v) in headers {
        req = req.header(k, expr::render_template(v, ctx)?);
    }
    if let Some(b) = body {
        let rendered_body = expr::render_json_value(b, ctx)?;
        let encoded = serde_json::to_string(&rendered_body).map_err(|e| e.to_string())?;
        req = req
            .header("Content-Type", "application/json")
            .body(encoded);
    }

    let resp = req
        .send()
        .map_err(|e| format!("HTTP request failed: {e}"))?;
    let status = resp.status();
    let bytes = resp
        .bytes()
        .map_err(|e| format!("HTTP response read failed: {e}"))?;
    if bytes.len() > MAX_OUTPUT_BYTES * 4 {
        return Err("HTTP response exceeded 1 MiB safety limit".into());
    }
    if !status.is_success() {
        let text = String::from_utf8_lossy(&bytes);
        return Err(format!(
            "HTTP {} failed: {}",
            status.as_u16(),
            text.chars().take(500).collect::<String>()
        ));
    }

    let data = if let Ok(json_val) = serde_json::from_slice::<Value>(&bytes) {
        if let Some(path) = extract_json_path.filter(|p| !p.trim().is_empty()) {
            expr::resolve_path(&json_val, path).unwrap_or(Value::Null)
        } else {
            json_val
        }
    } else {
        Value::String(String::from_utf8_lossy(&bytes).into_owned())
    };

    let outputs = json!({
        "status": status.as_u16(),
        "url": parsed.as_str(),
        "data": data,
    });
    let mut receipts = Vec::new();
    let mut artifact_paths = Vec::new();
    for path in &output_contract.artifacts {
        let receipt = validation::artifact(workspace, path)?;
        artifact_paths.push(receipt.path.clone());
        receipts.push(receipt);
    }
    let summary = truncate_summary(
        &serde_json::to_string_pretty(&outputs).unwrap_or_else(|_| "HTTP complete".into()),
    );
    let handoff = Handoff {
        protocol: "matscope.expert.result".into(),
        schema_version: 1,
        assignment_id: attempt_id.to_string(),
        status: HandoffStatus::Complete,
        summary,
        evidence: vec![Evidence::Source {
            url: parsed.to_string(),
            description: format!("HTTP {} response ({})", status.as_u16(), method_label(method)),
        }],
        artifacts: artifact_paths,
        limitations: Vec::new(),
    };
    Ok((handoff, Some(outputs), receipts))
}

fn method_label(m: HttpMethod) -> &'static str {
    match m {
        HttpMethod::Get => "GET",
        HttpMethod::Post => "POST",
        HttpMethod::Put => "PUT",
        HttpMethod::Patch => "PATCH",
        HttpMethod::Delete => "DELETE",
    }
}

fn check_ssrf(url: &reqwest::Url) -> Result<(), String> {
    let Some(host) = url.host_str() else {
        return Err("HTTP URL is missing host".into());
    };
    if host.eq_ignore_ascii_case("localhost") || host.ends_with(".local") {
        return Err("HTTP node blocks loopback or local network hosts by default".into());
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        if is_private_ip(&ip) {
            return Err("HTTP node blocks private or loopback IP addresses by default".into());
        }
    } else if let Ok(addrs) = (host, url.port_or_known_default().unwrap_or(80)).to_socket_addrs() {
        for addr in addrs {
            if is_private_ip(&addr.ip()) {
                return Err("HTTP node resolved to a blocked private/loopback IP".into());
            }
        }
    }
    Ok(())
}

fn is_private_ip(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_multicast()
        }
        IpAddr::V6(v6) => v6.is_loopback() || v6.is_unspecified() || v6.is_multicast(),
    }
}

#[allow(clippy::too_many_arguments)]
fn execute_tool(
    workspace: &Path,
    env: Option<&Env>,
    server_id: &str,
    tool_name: &str,
    arguments: &Value,
    output_contract: &OutputContract,
    attempt_id: &str,
    ctx: &Value,
    pool: Option<&mut McpSessionPool>,
) -> Result<(Handoff, Option<Value>, Vec<ArtifactReceipt>), String> {
    let rendered_args = expr::render_json_value(arguments, ctx)?;

    // Built-in safe host tools (`server_id == "matscope"`).
    let result_val = if server_id == "matscope" && tool_name.starts_with(super::thermal::TOOL_PREFIX) {
        super::thermal::execute(env.ok_or("Thermal research needs an application environment")?,
                                workspace, tool_name, ctx)?
    } else if server_id == "matscope" {
        execute_builtin_tool(workspace, tool_name, &rendered_args)?
    } else {
        let env = env.ok_or("MCP server tools require an initialized application environment")?;
        execute_mcp_tool(workspace, env, server_id, tool_name, &rendered_args, pool)?
    };

    let mut receipts = Vec::new();
    let mut artifact_paths = Vec::new();
    for path in &output_contract.artifacts {
        let receipt = validation::artifact(workspace, path)?;
        artifact_paths.push(receipt.path.clone());
        receipts.push(receipt);
    }

    let summary = truncate_summary(
        &serde_json::to_string_pretty(&result_val).unwrap_or_else(|_| "Tool complete".into()),
    );
    let handoff = Handoff {
        protocol: "matscope.expert.result".into(),
        schema_version: 1,
        assignment_id: attempt_id.to_string(),
        status: HandoffStatus::Complete,
        summary,
        evidence: artifact_paths
            .iter()
            .map(|p| Evidence::Artifact {
                path: p.clone(),
                description: format!("Output artifact from tool {server_id}/{tool_name}"),
            })
            .collect(),
        artifacts: artifact_paths,
        limitations: Vec::new(),
    };
    Ok((handoff, Some(result_val), receipts))
}

fn execute_builtin_tool(workspace: &Path, tool_name: &str, args: &Value) -> Result<Value, String> {
    match tool_name {
        "read_text_file" => {
            let path = args
                .get("path")
                .and_then(Value::as_str)
                .ok_or("matscope/read_text_file requires string 'path'")?;
            validation::relative_path(path)?;
            let target = workspace
                .join(path)
                .canonicalize()
                .map_err(|_| format!("File does not exist: {path}"))?;
            if !target.starts_with(workspace) || !target.is_file() {
                return Err("Target escapes workspace".into());
            }
            let bytes = std::fs::read(&target).map_err(|e| e.to_string())?;
            if bytes.len() > MAX_OUTPUT_BYTES {
                return Err("File exceeds 256 KiB inline tool limit".into());
            }
            Ok(json!({
                "path": path,
                "content": String::from_utf8_lossy(&bytes).into_owned(),
            }))
        }
        "list_files" => {
            let rel = args.get("path").and_then(Value::as_str).unwrap_or(".");
            let target = if rel == "." {
                workspace.to_path_buf()
            } else {
                validation::relative_path(rel)?;
                workspace
                    .join(rel)
                    .canonicalize()
                    .map_err(|_| format!("Directory does not exist: {rel}"))?
            };
            if !target.starts_with(workspace) || !target.is_dir() {
                return Err("Directory escapes workspace or is not a directory".into());
            }
            let mut entries = Vec::new();
            for item in std::fs::read_dir(&target).map_err(|e| e.to_string())? {
                let Ok(item) = item else { continue };
                let name = item.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') {
                    continue;
                }
                let is_dir = item.file_type().is_ok_and(|ft| ft.is_dir());
                entries.push(json!({ "name": name, "isDir": is_dir }));
                if entries.len() >= 200 {
                    break;
                }
            }
            Ok(json!({ "path": rel, "entries": entries }))
        }
        _ => Err(format!("Unknown built-in tool: matscope/{tool_name}")),
    }
}

fn execute_mcp_tool(
    workspace: &Path,
    env: &Env,
    server_id: &str,
    tool_name: &str,
    args: &Value,
    mut pool: Option<&mut McpSessionPool>,
) -> Result<Value, String> {
    let config_path = crate::runtime::effective_config_file(env)?;
    let raw = std::fs::read_to_string(&config_path)
        .map_err(|_| format!("OpenCode configuration unavailable for MCP server {server_id}"))?;
    let cfg: Value =
        serde_json::from_str(&raw).map_err(|_| "Invalid OpenCode MCP configuration".to_string())?;
    let server = cfg
        .pointer(&format!("/mcp/{server_id}"))
        .ok_or_else(|| format!("MCP server '{server_id}' is not configured"))?;
    if server.get("enabled") == Some(&Value::Bool(false)) {
        return Err(format!("MCP server '{server_id}' is disabled"));
    }

    let server_type = server.get("type").and_then(Value::as_str).unwrap_or("local");
    if server_type == "remote" {
        let url = server
            .get("url")
            .and_then(Value::as_str)
            .ok_or("Remote MCP server is missing URL")?;
        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| e.to_string())?;
        let body = serde_json::to_string(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": tool_name, "arguments": args }
        }))
        .map_err(|e| e.to_string())?;
        let resp = client
            .post(url)
            .header("Content-Type", "application/json")
            .body(body)
            .send()
            .map_err(|e| format!("Remote MCP call failed: {e}"))?;
        let bytes = resp.bytes().map_err(|e| e.to_string())?;
        let payload: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        if let Some(err) = payload.get("error") {
            return Err(format!("MCP tool error: {err}"));
        }
        return Ok(payload.get("result").cloned().unwrap_or(Value::Null));
    }

    let command = server
        .get("command")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("Local MCP server '{server_id}' has no command"))?;
    let prog = command
        .first()
        .and_then(Value::as_str)
        .ok_or("Invalid MCP command")?;
    let cmd_args: Vec<&str> = command.iter().skip(1).filter_map(Value::as_str).collect();

    let spawn_initialized = || -> Result<PooledMcpProcess, String> {
        let mut child = crate::runtime::quiet_command(prog)
            .args(&cmd_args)
            .current_dir(workspace)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Failed to start MCP server '{server_id}': {e}"))?;
        let mut stdin = child.stdin.take().ok_or("MCP stdin unavailable")?;
        let mut reader = BufReader::new(child.stdout.take().ok_or("MCP stdout unavailable")?);
        send_jsonrpc_line(
            &mut stdin,
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": {},
                    "clientInfo": { "name": "matscope-workflow", "version": "2.0.0" }
                }
            }),
        )?;
        let _init = read_jsonrpc_response(&mut reader, 1)?;
        send_jsonrpc_line(
            &mut stdin,
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        )?;
        Ok(PooledMcpProcess {
            child,
            stdin,
            reader,
            next_id: 2,
        })
    };

    if let Some(pool_ref) = pool.as_deref_mut() {
        let key = format!("{}::{server_id}", workspace.display());
        let proc_alive = pool_ref
            .processes
            .get_mut(&key)
            .is_some_and(|p| p.child.try_wait().ok().flatten().is_none());
        if !proc_alive {
            if let Some(mut stale) = pool_ref.processes.remove(&key) {
                let _ = stale.child.kill();
                let _ = stale.child.wait();
            }
            pool_ref.processes.insert(key.clone(), spawn_initialized()?);
        }
        let proc_entry = pool_ref
            .processes
            .get_mut(&key)
            .ok_or("Pooled MCP process missing")?;
        let req_id = proc_entry.next_id;
        proc_entry.next_id += 1;
        send_jsonrpc_line(
            &mut proc_entry.stdin,
            json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "method": "tools/call",
                "params": { "name": tool_name, "arguments": args }
            }),
        )?;
        let resp = match read_jsonrpc_response(&mut proc_entry.reader, req_id) {
            Ok(resp) => resp,
            Err(err) => {
                if let Some(mut stale) = pool_ref.processes.remove(&key) {
                    let _ = stale.child.kill();
                    let _ = stale.child.wait();
                }
                return Err(err);
            }
        };
        if let Some(err) = resp.get("error") {
            return Err(format!("MCP tool error: {err}"));
        }
        return Ok(resp.get("result").cloned().unwrap_or(Value::Null));
    }

    let mut proc_entry = spawn_initialized()?;
    send_jsonrpc_line(
        &mut proc_entry.stdin,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": tool_name, "arguments": args }
        }),
    )?;
    let call_resp = read_jsonrpc_response(&mut proc_entry.reader, 2);
    let _ = proc_entry.child.kill();
    let _ = proc_entry.child.wait();
    let resp = call_resp?;
    if let Some(err) = resp.get("error") {
        return Err(format!("MCP tool error: {err}"));
    }
    Ok(resp.get("result").cloned().unwrap_or(Value::Null))
}

/// Evaluate whether a node should be skipped because its `when` condition
/// disagrees with its `source_node`'s `selected_branch`, or because a required
/// non-`any_settled` dependency was skipped.
pub fn should_skip_node(snapshot: &Snapshot, node_exec: &NodeExecution) -> Option<String> {
    if node_exec.status != NodeStatus::Queued {
        return None;
    }
    if let Some(when) = node_exec.node.when() {
        let source = snapshot
            .nodes
            .iter()
            .find(|n| n.node.id() == when.source_node)?;
        if source.status == NodeStatus::Skipped {
            return Some(format!("Source branch node '{}' was skipped", when.source_node));
        }
        if source.status == NodeStatus::Complete {
            let selected = source
                .attempts
                .last()
                .and_then(|a| a.selected_branch.as_deref());
            if selected != Some(when.branch_id.as_str()) {
                return Some(format!(
                    "Branch '{}' not selected on '{}' (selected {:?})",
                    when.branch_id, when.source_node, selected
                ));
            }
        }
    }
    let deps = node_exec.node.dependencies();
    if deps.is_empty() {
        return None;
    }
    let any_settled = node_exec.node.is_any_settled_join();
    let mut skipped_count = 0usize;
    let mut failed_or_pending = false;
    for dep in deps {
        let Some(upstream) = snapshot.nodes.iter().find(|n| n.node.id() == dep) else {
            return None;
        };
        match upstream.status {
            NodeStatus::Skipped => {
                skipped_count += 1;
                if !any_settled {
                    return Some(format!("Upstream dependency '{dep}' was skipped"));
                }
            }
            NodeStatus::Complete => {}
            _ => {
                failed_or_pending = true;
            }
        }
    }
    if any_settled && !failed_or_pending && skipped_count == deps.len() {
        return Some("All upstream branches were skipped".into());
    }
    None
}

/// Execute a `Loop` node over a local array (`ForEach`) or condition (`While`),
/// delegating non-deterministic body steps (`llm`, `subworkflow`, etc.) to `custom_step`
/// while reusing a pooled stdio MCP session container.
#[allow(dead_code)]
pub fn execute_loop_inline(
    workspace: &Path,
    env: Option<&Env>,
    node: &WorkflowNode,
    attempt_id: &str,
    base_ctx: &Value,
) -> Result<(Handoff, Option<Value>, Vec<ArtifactReceipt>), String> {
    let mut pool = McpSessionPool::default();
    execute_loop_with_runner(
        workspace,
        env,
        node,
        attempt_id,
        base_ctx,
        &mut pool,
        &mut |body_node, sub_attempt, _| {
            Err(format!(
                "Loop body node '{}' kind '{}' ({sub_attempt}) requires top-level workflow execution",
                body_node.id(),
                body_node.kind_name()
            ))
        },
    )
}

#[allow(clippy::too_many_arguments)]
pub fn execute_loop_with_runner<F>(
    workspace: &Path,
    env: Option<&Env>,
    node: &WorkflowNode,
    attempt_id: &str,
    base_ctx: &Value,
    pool: &mut McpSessionPool,
    custom_step: &mut F,
) -> Result<(Handoff, Option<Value>, Vec<ArtifactReceipt>), String>
where
    F: FnMut(
        &WorkflowNode,
        &str,
        &Value,
    ) -> Result<(Handoff, Option<Value>, Vec<ArtifactReceipt>), String>,
{
    let WorkflowNode::Loop {
        mode,
        items_expr,
        condition_expr,
        max_iterations,
        body_nodes,
        output_contract,
        ..
    } = node
    else {
        return Err("Expected Loop node".into());
    };

    let items: Vec<Value> = match mode {
        LoopMode::ForEach => {
            let expr_str = items_expr
                .as_deref()
                .ok_or("ForEach loop is missing itemsExpr")?;
            let val = expr::resolve_path(base_ctx, expr_str)
                .unwrap_or_else(|| expr::eval_expr_value(expr_str, base_ctx).unwrap_or(Value::Null));
            match val {
                Value::Array(arr) => arr.into_iter().take(*max_iterations as usize).collect(),
                _ => return Err("Loop itemsExpr did not resolve to an array".into()),
            }
        }
        LoopMode::While => Vec::new(),
    };

    let mut results = Vec::new();
    let mut all_receipts = Vec::new();
    let mut seen_paths = HashSet::new();
    let limit = match mode {
        LoopMode::ForEach => items.len(),
        LoopMode::While => *max_iterations as usize,
    };

    for idx in 0..limit {
        let mut iter_ctx = base_ctx.clone();
        if let Some(obj) = iter_ctx.as_object_mut() {
            let loop_val = match mode {
                LoopMode::ForEach => json!({ "index": idx, "item": items[idx] }),
                LoopMode::While => json!({ "index": idx, "results": results }),
            };
            obj.insert("loop".into(), loop_val);
        }
        if *mode == LoopMode::While {
            let cond = condition_expr
                .as_deref()
                .ok_or("While loop is missing conditionExpr")?;
            if !expr::eval_condition(cond, &iter_ctx)? {
                break;
            }
        }

        // Topologically execute body_nodes sequentially per iteration (with conditional `when` skipping).
        let mut completed = HashSet::new();
        let mut body_statuses: HashMap<String, String> = HashMap::new();
        let mut body_branches: HashMap<String, String> = HashMap::new();
        let mut body_nodes_map: Map<String, Value> = iter_ctx
            .get("nodes")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let mut iter_outputs = Map::new();
        while completed.len() < body_nodes.len() {
            let before = completed.len();
            for body_node in body_nodes {
                if completed.contains(body_node.id()) {
                    continue;
                }
                if !body_node
                    .dependencies()
                    .iter()
                    .all(|d| completed.contains(d.as_str()))
                {
                    continue;
                }
                let skip_due_to_when = body_node.when().is_some_and(|w| {
                    body_statuses.get(&w.source_node).map(String::as_str) == Some("skipped")
                        || body_branches.get(&w.source_node).map(String::as_str) != Some(w.branch_id.as_str())
                });
                let skip_due_to_dep = !body_node.is_any_settled_join()
                    && body_node
                        .dependencies()
                        .iter()
                        .any(|d| body_statuses.get(d).map(String::as_str) == Some("skipped"));
                if skip_due_to_when || skip_due_to_dep {
                    body_statuses.insert(body_node.id().to_string(), "skipped".into());
                    body_nodes_map.insert(
                        body_node.id().to_string(),
                        json!({ "status": "skipped", "outputs": {} }),
                    );
                    completed.insert(body_node.id().to_string());
                    continue;
                }
                if let Some(obj) = iter_ctx.as_object_mut() {
                    obj.insert("nodes".into(), Value::Object(body_nodes_map.clone()));
                }
                let sub_attempt = format!("{attempt_id}-iter{idx}-{}", body_node.id());
                let (sub_handoff, sub_out, sub_receipts, sub_branch) = match body_node {
                    WorkflowNode::Template { .. } | WorkflowNode::IfElse { .. } => {
                        match execute_inline(body_node, &sub_attempt, &iter_ctx) {
                            Ok((h, o, b)) => (h, o, Vec::new(), b),
                            Err(err) if body_node.on_error() == ErrorBehavior::Continue => {
                                let (h, o, rs) = continue_on_error_outcome(&sub_attempt, &err);
                                (h, Some(o), rs, None)
                            }
                            Err(err) => return Err(err),
                        }
                    }
                    WorkflowNode::Code { .. }
                    | WorkflowNode::Http { .. }
                    | WorkflowNode::Tool { .. } => {
                        let (h, o, rs) = execute_async_node_with_pool(
                            workspace,
                            env,
                            body_node,
                            &sub_attempt,
                            &iter_ctx,
                            Some(pool),
                        )?;
                        (h, o, rs, None)
                    }
                    _ => match custom_step(body_node, &sub_attempt, &iter_ctx) {
                        Ok((h, o, rs)) => (h, o, rs, None),
                        Err(err) if body_node.on_error() == ErrorBehavior::Continue => {
                            let (h, o, rs) = continue_on_error_outcome(&sub_attempt, &err);
                            (h, Some(o), rs, None)
                        }
                        Err(err) => return Err(err),
                    },
                };
                for r in sub_receipts {
                    if seen_paths.insert(r.path.clone()) {
                        all_receipts.push(r);
                    }
                }
                let node_out = sub_out.clone().unwrap_or(Value::Null);
                if let Some(b) = &sub_branch {
                    body_branches.insert(body_node.id().to_string(), b.clone());
                }
                body_statuses.insert(body_node.id().to_string(), "complete".into());
                iter_outputs.insert(body_node.id().to_string(), node_out.clone());
                body_nodes_map.insert(
                    body_node.id().to_string(),
                    json!({
                        "status": "complete",
                        "outputs": node_out,
                        "handoff": sub_handoff,
                        "selectedBranch": sub_branch,
                    }),
                );
                completed.insert(body_node.id().to_string());
            }
            if completed.len() == before {
                return Err("Loop body failed to make topological progress".into());
            }
        }
        results.push(Value::Object(iter_outputs));
    }

    for path in &output_contract.artifacts {
        if seen_paths.insert(path.clone()) {
            all_receipts.push(validation::artifact(workspace, path)?);
        }
    }
    let artifacts: Vec<String> = all_receipts.iter().map(|r| r.path.clone()).collect();
    let outputs = json!({
        "iterations": results.len(),
        "results": results,
    });
    let handoff = Handoff {
        protocol: "matscope.expert.result".into(),
        schema_version: 1,
        assignment_id: attempt_id.to_string(),
        status: HandoffStatus::Complete,
        summary: format!("Completed {} loop iteration(s).", results.len()),
        evidence: artifacts
            .iter()
            .map(|p| Evidence::Artifact {
                path: p.clone(),
                description: "Loop iteration output artifact".into(),
            })
            .collect(),
        artifacts,
        limitations: Vec::new(),
    };
    Ok((handoff, Some(outputs), all_receipts))
}

fn truncate_summary(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return "Completed deterministic step.".into();
    }
    trimmed.chars().take(28_000).collect()
}
