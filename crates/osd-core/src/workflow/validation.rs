use super::expr;
use super::types::*;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path};

fn nonempty(value: &str, label: &str, limit: usize) -> Result<(), String> {
    if value.trim().is_empty() || value.len() > limit || value.contains('\0') {
        return Err(format!(
            "{label} must be nonempty text within {limit} bytes"
        ));
    }
    Ok(())
}

pub fn identity(value: &str) -> Result<(), String> {
    if value.len() > 128
        || value.is_empty()
        || !value
            .chars()
            .all(|c| c.is_alphanumeric() || "._:-".contains(c))
    {
        return Err("Invalid workflow identity".into());
    }
    Ok(())
}

pub fn relative_path(value: &str) -> Result<(), String> {
    nonempty(value, "Artifact path", 4096)?;
    if value.contains(':')
        || value.contains('\\')
        || value.chars().any(|c| c.is_control())
        || value.starts_with('/')
        || value
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
        || Path::new(value)
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err("Artifact paths must be workspace-relative without traversal".into());
    }
    Ok(())
}

fn validate_model_policy(model: &ModelPolicy) -> Result<(), String> {
    if let ModelPolicy::Pinned { model_id, variant } = model {
        nonempty(model_id, "Model", 256)?;
        if !model_id.contains('/')
            || model_id.starts_with('/')
            || model_id.ends_with('/')
            || model_id.contains(char::is_whitespace)
        {
            return Err("Pinned model must use provider/model identity".into());
        }
        if let Some(v) = variant {
            nonempty(v, "Variant", 256)?;
        }
    }
    Ok(())
}

fn validate_io(inputs: &[ArtifactInput], output_contract: &OutputContract) -> Result<(), String> {
    if inputs.len() > 100 || output_contract.artifacts.len() > 100 {
        return Err("Too many artifact references".into());
    }
    for input in inputs {
        relative_path(&input.path)?;
        nonempty(&input.description, "Input description", 4000)?;
    }
    for path in &output_contract.artifacts {
        relative_path(path)?;
    }
    Ok(())
}

fn validate_http_url(url: &str) -> Result<(), String> {
    nonempty(url, "HTTP URL", 8192)?;
    // Allow variable placeholders like https://api.example.com/items/{{#inputs.id#}}
    // by substituting placeholders with a safe token before URL parsing.
    let probe = sanitize_template_for_url(url);
    let parsed = reqwest::Url::parse(&probe).map_err(|_| "Invalid HTTP node URL".to_string())?;
    if !matches!(parsed.scheme(), "https" | "http")
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err("HTTP node must use an http/https URL without embedded credentials".into());
    }
    Ok(())
}

fn sanitize_template_for_url(url: &str) -> String {
    let mut out = String::with_capacity(url.len());
    let mut rest = url;
    while let Some(start) = rest.find("{{#") {
        out.push_str(&rest[..start]);
        if let Some(end) = rest[start + 3..].find("#}}") {
            out.push_str("var");
            rest = &rest[start + 3 + end + 3..];
        } else {
            out.push_str(&rest[start..]);
            rest = "";
        }
    }
    out.push_str(rest);
    out
}

fn validate_fields(fields: &[WorkflowInputField]) -> Result<(), String> {
    if fields.len() > 64 {
        return Err("Too many input fields".into());
    }
    let mut keys = HashSet::new();
    for field in fields {
        identity(&field.key)?;
        if !keys.insert(field.key.as_str()) {
            return Err(format!("Duplicate input field key: {}", field.key));
        }
        nonempty(&field.label, "Input field label", 500)?;
        if let Some(desc) = &field.description {
            nonempty(desc, "Input field description", 2000)?;
        }
    }
    Ok(())
}

fn collect_node_templates(node: &WorkflowNode) -> Vec<(String, bool)> {
    let mut items = Vec::new();
    match node {
        WorkflowNode::Agent { goal, viewpoint, .. } => {
            items.push((goal.clone(), true));
            if let Some(v) = viewpoint {
                items.push((v.clone(), true));
            }
        }
        WorkflowNode::Llm {
            system_prompt,
            user_prompt,
            ..
        } => {
            if let Some(sys) = system_prompt {
                items.push((sys.clone(), true));
            }
            items.push((user_prompt.clone(), true));
        }
        WorkflowNode::Code { script, args, .. } => {
            if let Some(s) = script {
                items.push((s.clone(), true));
            }
            for arg in args {
                items.push((arg.clone(), true));
            }
        }
        WorkflowNode::Tool { arguments, .. } => {
            if let Ok(raw) = serde_json::to_string(arguments) {
                items.push((raw, true));
            }
        }
        WorkflowNode::Http {
            url,
            headers,
            query,
            body,
            ..
        } => {
            items.push((url.clone(), true));
            for v in headers.values().chain(query.values()) {
                items.push((v.clone(), true));
            }
            if let Some(b) = body {
                if let Ok(raw) = serde_json::to_string(b) {
                    items.push((raw, true));
                }
            }
        }
        WorkflowNode::Template {
            template: TemplateKind::Jinja | TemplateKind::JsonExtract,
            source: Some(src),
            ..
        } => {
            items.push((src.clone(), matches!(node, WorkflowNode::Template { template: TemplateKind::Jinja, .. })));
        }
        WorkflowNode::IfElse { branches, .. } => {
            for b in branches {
                items.push((b.condition.clone(), false));
            }
        }
        WorkflowNode::Loop {
            items_expr,
            condition_expr,
            ..
        } => {
            if let Some(e) = items_expr {
                items.push((e.clone(), false));
            }
            if let Some(e) = condition_expr {
                items.push((e.clone(), false));
            }
        }
        WorkflowNode::HumanGate { prompt, .. } => {
            items.push((prompt.clone(), true));
        }
        WorkflowNode::Subworkflow { input_mapping, .. } => {
            for v in input_mapping.values() {
                items.push((v.clone(), true));
            }
        }
        WorkflowNode::Template { .. } => {}
    }
    items
}

fn validate_nodes(
    nodes: &[WorkflowNode],
    max_nodes: usize,
    in_loop: bool,
    outer_ancestors: Option<&HashSet<String>>,
) -> Result<(), String> {
    if nodes.is_empty() || nodes.len() > max_nodes {
        return Err("Workflow node count is empty or exceeds limit".into());
    }
    let mut map = HashMap::new();
    for n in nodes {
        identity(n.id())?;
        if map.insert(n.id(), n).is_some() {
            return Err("Duplicate workflow node identity".into());
        }
        if let Some(policy) = n.retry_policy() {
            if policy.max_retries > 3 {
                return Err("Retry maxRetries cannot exceed 3".into());
            }
            if !(100..=10_000).contains(&policy.backoff_ms) {
                return Err("Retry backoffMs must be between 100 and 10000 ms".into());
            }
        }
        match n {
            WorkflowNode::Agent {
                expert_id,
                goal,
                model,
                skills,
                inputs,
                viewpoint,
                output_contract,
                ..
            } => {
                identity(expert_id)?;
                if expert_id == "reviewer" {
                    return Err("Independent Reviewer is not a workflow research worker".into());
                }
                nonempty(goal, "Node goal", 30_000)?;
                if let Some(v) = viewpoint {
                    nonempty(v, "Viewpoint", 10_000)?;
                }
                for skill in skills {
                    identity(skill)?;
                }
                validate_io(inputs, output_contract)?;
                validate_model_policy(model)?;
            }
            WorkflowNode::Llm {
                model,
                system_prompt,
                user_prompt,
                temperature,
                inputs,
                output_contract,
                ..
            } => {
                if let Some(sys) = system_prompt {
                    nonempty(sys, "System prompt", 30_000)?;
                }
                nonempty(user_prompt, "User prompt", 30_000)?;
                if let Some(t) = temperature {
                    if !t.is_finite() || !(0.0..=2.0).contains(t) {
                        return Err("LLM temperature must be between 0.0 and 2.0".into());
                    }
                }
                validate_io(inputs, output_contract)?;
                validate_model_policy(model)?;
            }
            WorkflowNode::Code {
                script,
                script_path,
                args,
                inputs,
                output_contract,
                timeout_sec,
                ..
            } => {
                if script.as_deref().is_none_or(|s| s.trim().is_empty())
                    && script_path.as_deref().is_none_or(|s| s.trim().is_empty())
                {
                    return Err("Code node requires either inline script or scriptPath".into());
                }
                if let Some(s) = script {
                    nonempty(s, "Code script", 100_000)?;
                }
                if let Some(p) = script_path {
                    relative_path(p)?;
                }
                if args.len() > 64 {
                    return Err("Too many script arguments".into());
                }
                if let Some(t) = timeout_sec {
                    if !(1..=3600).contains(t) {
                        return Err("Code timeout must be between 1 and 3600 seconds".into());
                    }
                }
                validate_io(inputs, output_contract)?;
            }
            WorkflowNode::Tool {
                server_id,
                tool_name,
                output_contract,
                ..
            } => {
                identity(server_id)?;
                nonempty(tool_name, "Tool name", 256)?;
                validate_io(&[], output_contract)?;
            }
            WorkflowNode::Http {
                url,
                headers,
                query,
                timeout_sec,
                output_contract,
                ..
            } => {
                validate_http_url(url)?;
                if headers.len() > 64 || query.len() > 64 {
                    return Err("Too many HTTP headers or query parameters".into());
                }
                if let Some(t) = timeout_sec {
                    if !(1..=300).contains(t) {
                        return Err("HTTP timeout must be between 1 and 300 seconds".into());
                    }
                }
                validate_io(&[], output_contract)?;
            }
            WorkflowNode::Template {
                depends_on,
                template,
                source,
                ..
            } => match template {
                TemplateKind::Join => {
                    if depends_on.is_empty() {
                        return Err("A join template requires dependencies".into());
                    }
                }
                TemplateKind::Jinja | TemplateKind::JsonExtract => {
                    let src = source
                        .as_deref()
                        .ok_or("Jinja/JSON extract template requires a source expression")?;
                    nonempty(src, "Template source", 100_000)?;
                }
            },
            WorkflowNode::IfElse {
                branches,
                default_branch_id,
                ..
            } => {
                if branches.is_empty() || branches.len() > 16 {
                    return Err("If/Else node must define 1 to 16 conditional branches".into());
                }
                identity(default_branch_id)?;
                let mut branch_ids = HashSet::new();
                branch_ids.insert(default_branch_id.as_str());
                for branch in branches {
                    identity(&branch.id)?;
                    if !branch_ids.insert(branch.id.as_str()) {
                        return Err("Duplicate branch ID in If/Else node".into());
                    }
                    nonempty(&branch.label, "Branch label", 256)?;
                    nonempty(&branch.condition, "Branch condition", 4096)?;
                    // Dry-parse syntax check against empty context is deferred or checked for balanced quotes/parens:
                    if let Err(err) = expr::eval_expr_value(&branch.condition, &serde_json::json!({})) {
                        // Ignore runtime type errors against null context, only fail on syntax errors?
                        // Actually tokenize+parse errors vs runtime type errors:
                        if err.contains("Unsupported character")
                            || err.contains("Unterminated")
                            || err.contains("Unexpected token")
                            || err.contains("Unexpected end")
                            || err.contains("Missing")
                            || err.contains("Invalid numeric")
                        {
                            return Err(err);
                        }
                    }
                }
            }
            WorkflowNode::Loop {
                mode,
                items_expr,
                condition_expr,
                max_iterations,
                output_contract,
                ..
            } => {
                if in_loop {
                    return Err("Nested loop nodes are not supported".into());
                }
                if !(1..=20).contains(max_iterations) {
                    return Err("Loop maxIterations must be between 1 and 20".into());
                }
                match mode {
                    LoopMode::ForEach => {
                        let expr_str = items_expr
                            .as_deref()
                            .ok_or("ForEach loop requires itemsExpr")?;
                        nonempty(expr_str, "Loop itemsExpr", 4096)?;
                    }
                    LoopMode::While => {
                        let expr_str = condition_expr
                            .as_deref()
                            .ok_or("While loop requires conditionExpr")?;
                        nonempty(expr_str, "Loop conditionExpr", 4096)?;
                    }
                }
                validate_io(&[], output_contract)?;
            }
            WorkflowNode::HumanGate {
                prompt,
                review_artifacts,
                form_fields,
                ..
            } => {
                nonempty(prompt, "Human gate prompt", 10_000)?;
                if review_artifacts.len() > 100 {
                    return Err("Too many review artifacts".into());
                }
                for path in review_artifacts {
                    relative_path(path)?;
                }
                validate_fields(form_fields)?;
            }
            WorkflowNode::Subworkflow {
                workflow_id,
                scope,
                input_mapping,
                ..
            } => {
                identity(workflow_id)?;
                if !matches!(scope.as_str(), "project" | "builtin") {
                    return Err("Subworkflow scope must be 'project' or 'builtin'".into());
                }
                if input_mapping.len() > 64 {
                    return Err("Too many subworkflow input mappings".into());
                }
            }
        }
    }

    for node in nodes {
        let mut seen = HashSet::new();
        for dep in node.dependencies() {
            if !map.contains_key(dep.as_str()) || dep == node.id() || !seen.insert(dep) {
                return Err("Invalid, missing, self, or duplicate dependency".into());
            }
        }
        if let Some(when) = node.when() {
            identity(&when.source_node)?;
            identity(&when.branch_id)?;
            if !node.dependencies().iter().any(|d| d == &when.source_node) {
                return Err("Branch condition sourceNode must be listed in dependsOn".into());
            }
            if let Some(WorkflowNode::IfElse {
                branches,
                default_branch_id,
                ..
            }) = map.get(when.source_node.as_str())
            {
                let valid_branch = when.branch_id == *default_branch_id
                    || branches.iter().any(|b| b.id == when.branch_id);
                if !valid_branch {
                    return Err(format!(
                        "Branch condition references unknown branch '{}' on {}",
                        when.branch_id, when.source_node
                    ));
                }
            }
        }
    }

    // Topological sort and ancestor calculation.
    let mut ancestors: HashMap<&str, HashSet<String>> = HashMap::new();
    let mut done = HashSet::new();
    while done.len() < nodes.len() {
        let before = done.len();
        for node in nodes {
            if done.contains(node.id()) {
                continue;
            }
            if node
                .dependencies()
                .iter()
                .all(|d| done.contains(d.as_str()))
            {
                let mut set = HashSet::new();
                for dep in node.dependencies() {
                    set.insert(dep.clone());
                    if let Some(dep_anc) = ancestors.get(dep.as_str()) {
                        set.extend(dep_anc.iter().cloned());
                    }
                }
                ancestors.insert(node.id(), set);
                done.insert(node.id());
            }
        }
        if done.len() == before {
            return Err("Workflow dependencies contain a cycle".into());
        }
    }

    // Validate variable references and loop bodies using computed ancestors.
    for node in nodes {
        let mut allowed = ancestors.get(node.id()).cloned().unwrap_or_default();
        if let Some(outer) = outer_ancestors {
            allowed.extend(outer.iter().cloned());
        }
        for (text, is_template) in collect_node_templates(node) {
            for target_id in expr::referenced_node_ids(&text, is_template) {
                if !allowed.contains(&target_id) {
                    return Err(format!(
                        "Node '{}' references unavailable or non-ancestor node '{}'",
                        node.id(),
                        target_id
                    ));
                }
            }
        }
        if let WorkflowNode::Loop { body_nodes, .. } = node {
            validate_nodes(body_nodes, max_nodes, true, Some(&allowed))?;
        }
    }

    Ok(())
}

pub fn definition(value: &Definition) -> Result<(), String> {
    if !supported_definition_schema(value.schema_version) {
        return Err("Unsupported workflow schema version".into());
    }
    nonempty(&value.title, "Title", 500)?;
    nonempty(&value.goal, "Goal", 30_000)?;
    validate_fields(&value.inputs_schema)?;
    let l = &value.limits;
    if !(1..=8).contains(&l.max_parallel_nodes)
        || !(1..=64).contains(&l.max_nodes)
        || !(1..=5).contains(&l.max_attempts)
        || !(1..=1000).contains(&l.max_assignments)
        || value.nodes.is_empty()
        || value.nodes.len() > l.max_nodes as usize
    {
        return Err("Workflow node, parallelism, attempt, or assignment limit is invalid".into());
    }
    let total_nodes: usize = value
        .nodes
        .iter()
        .map(|n| match n {
            WorkflowNode::Loop { body_nodes, .. } => 1 + body_nodes.len(),
            _ => 1,
        })
        .sum();
    if total_nodes > l.max_nodes as usize {
        return Err("Total workflow nodes including loop bodies exceed maxNodes limit".into());
    }
    validate_nodes(&value.nodes, l.max_nodes as usize, false, None)?;
    let map: HashSet<&str> = value.nodes.iter().map(WorkflowNode::id).collect();
    if let Some(canvas) = &value.canvas {
        for (id, position) in &canvas.positions {
            if !map.contains(id.as_str())
                || !position.x.is_finite()
                || !position.y.is_finite()
                || position.x.abs() > 100_000.0
                || position.y.abs() > 100_000.0
            {
                return Err("Workflow canvas positions must refer to existing nodes and use finite coordinates".into());
            }
        }
    }
    Ok(())
}

pub fn artifact(workspace: &Path, path: &str) -> Result<ArtifactReceipt, String> {
    relative_path(path)?;
    let file = workspace
        .join(path)
        .canonicalize()
        .map_err(|_| format!("Artifact does not exist: {path}"))?;
    if !file.starts_with(workspace) || !file.is_file() {
        return Err("Artifact escapes the workspace or is not a file".into());
    }
    use std::io::Read;
    let mut input = std::fs::File::open(&file).map_err(|e| e.to_string())?;
    let mut digest = Sha256::new();
    let mut buffer = [0_u8; 65_536];
    let mut size = 0;
    loop {
        let bytes = input.read(&mut buffer).map_err(|e| e.to_string())?;
        if bytes == 0 {
            break;
        }
        digest.update(&buffer[..bytes]);
        size += bytes as u64;
    }
    Ok(ArtifactReceipt {
        path: path.into(),
        sha256: format!("{:x}", digest.finalize()),
        size,
    })
}

pub fn handoff(
    workspace: &Path,
    request: &ExecutionRequest,
    value: &Handoff,
) -> Result<Vec<ArtifactReceipt>, String> {
    if value.protocol != "matscope.expert.result"
        || value.schema_version != 1
        || value.assignment_id != request.attempt_id
    {
        return Err("Expert handoff protocol or assignment does not match".into());
    }
    nonempty(&value.summary, "Handoff summary", 30_000)?;
    if value.evidence.len() > 100 || value.artifacts.len() > 100 || value.limitations.len() > 100 {
        return Err("Expert handoff has excessive entries".into());
    }
    for e in &value.evidence {
        match e {
            Evidence::Artifact { path, description } => {
                artifact(workspace, path)?;
                nonempty(description, "Evidence description", 4000)?;
            }
            Evidence::Source { url, description } => {
                let parsed = reqwest::Url::parse(url).map_err(|_| "Invalid source URL")?;
                if !matches!(parsed.scheme(), "https" | "http")
                    || !parsed.username().is_empty()
                    || parsed.password().is_some()
                {
                    return Err("Evidence must use a public HTTP source reference".into());
                }
                nonempty(description, "Evidence description", 4000)?;
            }
        }
    }
    for limitation in &value.limitations {
        nonempty(limitation, "Limitation", 4000)?;
    }
    let mut paths = HashSet::new();
    let mut receipts = Vec::new();
    for path in value
        .artifacts
        .iter()
        .chain(value.evidence.iter().filter_map(|e| match e {
            Evidence::Artifact { path, .. } => Some(path),
            _ => None,
        }))
    {
        if paths.insert(path) {
            receipts.push(artifact(workspace, path)?);
        }
    }
    if let Some(output_contract) = request.node.output_contract() {
        if output_contract.require_evidence && value.evidence.is_empty() {
            return Err("Output contract requires evidence".into());
        }
        for expected in &output_contract.artifacts {
            if !value.artifacts.contains(expected) {
                return Err(format!("Missing contracted artifact: {expected}"));
            }
        }
    }
    Ok(receipts)
}
