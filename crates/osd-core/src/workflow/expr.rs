//! Variable pool assembly, template rendering, and safe condition evaluation
//! for MatScope workflow nodes (`if_else`, `template`, `http`, `tool`, `code`,
//! `llm`, and `loop`).

use super::types::Snapshot;
use serde_json::{Map, Value};
use std::collections::BTreeSet;

const MAX_EXPR_BYTES: usize = 4096;
const MAX_EXPR_DEPTH: usize = 32;
const MAX_TEMPLATE_BYTES: usize = 200_000;

/// Build the runtime variable context exposed to expressions and templates.
///
/// Shape:
/// ```json
/// {
///   "inputs": { ... },
///   "nodes": {
///     "<nodeId>": {
///       "status": "complete",
///       "outputs": { ... },
///       "selectedBranch": "...",
///       "handoff": { "summary": "...", "status": "...", "artifacts": [...] },
///       "artifacts": [{ "path": "...", "sha256": "...", "size": 123 }]
///     }
///   },
///   "loop": { ... } // optional
/// }
/// ```
pub fn build_context(snapshot: &Snapshot, loop_ctx: Option<&Value>) -> Value {
    let mut nodes_map = Map::new();
    for entry in &snapshot.nodes {
        let mut node_obj = Map::new();
        node_obj.insert(
            "status".into(),
            serde_json::to_value(&entry.status).unwrap_or(Value::Null),
        );
        if let Some(attempt) = entry.attempts.last() {
            if let Some(outputs) = &attempt.outputs {
                node_obj.insert("outputs".into(), outputs.clone());
            } else {
                node_obj.insert("outputs".into(), Value::Object(Map::new()));
            }
            if let Some(branch) = &attempt.selected_branch {
                node_obj.insert("selectedBranch".into(), Value::String(branch.clone()));
            }
            if let Some(handoff) = &attempt.handoff {
                node_obj.insert(
                    "handoff".into(),
                    serde_json::to_value(handoff).unwrap_or(Value::Null),
                );
            }
            node_obj.insert(
                "artifacts".into(),
                serde_json::to_value(&attempt.artifacts).unwrap_or(Value::Array(Vec::new())),
            );
        } else {
            node_obj.insert("outputs".into(), Value::Object(Map::new()));
            node_obj.insert("artifacts".into(), Value::Array(Vec::new()));
        }
        nodes_map.insert(entry.node.id().to_string(), Value::Object(node_obj));
    }
    let mut root = Map::new();
    root.insert("inputs".into(), Value::Object(snapshot.inputs.clone()));
    root.insert("nodes".into(), Value::Object(nodes_map));
    root.insert("thermalResearch".into(), Value::Bool(snapshot.thermal_completion.is_some()));
    if let Some(loop_val) = loop_ctx {
        root.insert("loop".into(), loop_val.clone());
    }
    Value::Object(root)
}

/// Extract all `{{#...#}}` expressions referenced in a template string.
pub fn extract_variable_refs(text: &str) -> Vec<String> {
    let mut refs = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("{{#") {
        let after = &rest[start + 3..];
        let Some(end) = after.find("#}}") else {
            break;
        };
        let inner = after[..end].trim();
        let path_part = inner.split('|').next().unwrap_or("").trim();
        if !path_part.is_empty() {
            refs.push(path_part.to_string());
        }
        rest = &after[end + 3..];
    }
    refs
}

fn extract_dotted_node_id(rest: &str) -> Option<&str> {
    for marker in [".outputs", ".handoff", ".artifacts", ".status", ".selectedBranch"] {
        if let Some(pos) = rest.find(marker) {
            let candidate = &rest[..pos];
            if !candidate.is_empty() {
                return Some(candidate);
            }
        }
    }
    rest.split(['.', '[']).next().filter(|s| !s.is_empty())
}

/// Collect `nodeId` roots referenced via `nodes.<id>...` in `{{#...#}}` or an expression.
pub fn referenced_node_ids(expr_or_template: &str, is_template: bool) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    if is_template {
        for reference in extract_variable_refs(expr_or_template) {
            if let Some(rest) = reference.strip_prefix("nodes.") {
                if let Some(id) = extract_dotted_node_id(rest) {
                    ids.insert(id.to_string());
                }
            }
        }
    } else {
        // Scan identifiers matching `nodes.<id>` outside string quotes.
        let chars: Vec<char> = expr_or_template.chars().collect();
        let mut i = 0;
        let mut quote: Option<char> = None;
        while i < chars.len() {
            let c = chars[i];
            if let Some(q) = quote {
                if c == '\\' {
                    i += 2;
                    continue;
                }
                if c == q {
                    quote = None;
                }
                i += 1;
                continue;
            }
            if c == '\'' || c == '"' {
                quote = Some(c);
                i += 1;
                continue;
            }
            if let Some(after_nodes) = expr_or_template
                .get(byte_offset(&chars, i)..)
                .and_then(|s| s.strip_prefix("nodes."))
            {
                let prev_ok = i == 0 || !(chars[i - 1].is_alphanumeric() || chars[i - 1] == '_');
                if prev_ok {
                    let mut end_tok = 0;
                    for ch in after_nodes.chars() {
                        if ch.is_alphanumeric() || "._:-".contains(ch) {
                            end_tok += ch.len_utf8();
                        } else {
                            break;
                        }
                    }
                    if let Some(id) = extract_dotted_node_id(&after_nodes[..end_tok]) {
                        ids.insert(id.to_string());
                    }
                    i += 6 + after_nodes[..end_tok].chars().count();
                    continue;
                }
            }
            i += 1;
        }
    }
    ids
}

fn byte_offset(chars: &[char], idx: usize) -> usize {
    chars[..idx].iter().map(|c| c.len_utf8()).sum()
}

/// Resolve a dot/bracket path against a JSON context value.
/// Supports `nodes.audit.outputs.rows[0].count` and `inputs.topic`.
pub fn resolve_path(ctx: &Value, path: &str) -> Option<Value> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut current = ctx;
    for segment in trimmed.split('.') {
        if segment.is_empty() {
            return None;
        }
        let mut remainder = segment;
        while !remainder.is_empty() {
            if let Some(bracket) = remainder.find('[') {
                if bracket > 0 {
                    let key = &remainder[..bracket];
                    current = current.get(key)?;
                }
                let after = &remainder[bracket + 1..];
                let close = after.find(']')?;
                let index_str = after[..close].trim();
                let index: usize = index_str.parse().ok()?;
                current = current.get(index)?;
                remainder = &after[close + 1..];
            } else {
                current = current.get(remainder)?;
                remainder = "";
            }
        }
    }
    Some(current.clone())
}

fn value_to_string(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        Value::Array(_) | Value::Object(_) => serde_json::to_string(value).unwrap_or_default(),
    }
}

fn apply_filter(value: Option<Value>, filter_expr: &str) -> Result<Value, String> {
    let filter = filter_expr.trim();
    if filter == "json" {
        let v = value.unwrap_or(Value::Null);
        return Ok(Value::String(
            serde_json::to_string(&v).map_err(|e| e.to_string())?,
        ));
    }
    if filter == "pretty_json" {
        let v = value.unwrap_or(Value::Null);
        return Ok(Value::String(
            serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?,
        ));
    }
    if filter == "length" {
        let len = match value.as_ref() {
            Some(Value::Array(arr)) => arr.len(),
            Some(Value::Object(map)) => map.len(),
            Some(Value::String(s)) => s.chars().count(),
            _ => 0,
        };
        return Ok(Value::Number((len as u64).into()));
    }
    if filter == "upper" {
        return Ok(Value::String(
            value.map(|v| value_to_string(&v).to_uppercase()).unwrap_or_default(),
        ));
    }
    if filter == "lower" {
        return Ok(Value::String(
            value.map(|v| value_to_string(&v).to_lowercase()).unwrap_or_default(),
        ));
    }
    if filter == "trim" {
        return Ok(Value::String(
            value.map(|v| value_to_string(&v).trim().to_string()).unwrap_or_default(),
        ));
    }
    if let Some(arg) = filter
        .strip_prefix("join(")
        .and_then(|s| s.strip_suffix(')'))
    {
        let sep = unquote_arg(arg.trim())?;
        let joined = match value {
            Some(Value::Array(items)) => items
                .iter()
                .map(value_to_string)
                .collect::<Vec<_>>()
                .join(&sep),
            Some(other) => value_to_string(&other),
            None => String::new(),
        };
        return Ok(Value::String(joined));
    }
    if let Some(arg) = filter
        .strip_prefix("default(")
        .and_then(|s| s.strip_suffix(')'))
    {
        let fallback = unquote_arg(arg.trim())?;
        let is_empty = match &value {
            None | Some(Value::Null) => true,
            Some(Value::String(s)) => s.is_empty(),
            _ => false,
        };
        return Ok(if is_empty {
            Value::String(fallback)
        } else {
            value.unwrap_or(Value::Null)
        });
    }
    Err(format!("Unsupported template filter: {filter}"))
}

fn unquote_arg(arg: &str) -> Result<String, String> {
    if (arg.starts_with('"') && arg.ends_with('"')) || (arg.starts_with('\'') && arg.ends_with('\''))
    {
        if arg.len() >= 2 {
            return Ok(arg[1..arg.len() - 1].to_string());
        }
    }
    Err(format!("Filter argument must be a quoted string: {arg}"))
}

fn eval_template_expr(expr: &str, ctx: &Value) -> Result<Value, String> {
    let mut parts = expr.split('|');
    let base = parts.next().unwrap_or("").trim();
    let mut current = resolve_path(ctx, base);
    for filter in parts {
        current = Some(apply_filter(current, filter)?);
    }
    Ok(current.unwrap_or(Value::Null))
}

/// Render a template string replacing `{{#...#}}` placeholders.
pub fn render_template(template: &str, ctx: &Value) -> Result<String, String> {
    if template.len() > MAX_TEMPLATE_BYTES {
        return Err("Template exceeds maximum length".into());
    }
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("{{#") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 3..];
        let Some(end) = after.find("#}}") else {
            return Err("Unclosed '{{#' template placeholder".into());
        };
        let expr = after[..end].trim();
        let val = eval_template_expr(expr, ctx)?;
        out.push_str(&value_to_string(&val));
        if out.len() > MAX_TEMPLATE_BYTES * 2 {
            return Err("Rendered template exceeded output limit".into());
        }
        rest = &after[end + 3..];
    }
    out.push_str(rest);
    Ok(out)
}

/// Render a JSON value tree recursively.
/// If a JSON string is an exact single placeholder `"{{#path#}}"`, preserve its native JSON type.
pub fn render_json_value(value: &Value, ctx: &Value) -> Result<Value, String> {
    match value {
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.starts_with("{{#")
                && trimmed.ends_with("#}}")
                && trimmed[3..trimmed.len() - 3].find("#}}").is_none()
            {
                let expr = trimmed[3..trimmed.len() - 3].trim();
                eval_template_expr(expr, ctx)
            } else {
                Ok(Value::String(render_template(s, ctx)?))
            }
        }
        Value::Array(items) => items
            .iter()
            .map(|item| render_json_value(item, ctx))
            .collect::<Result<Vec<_>, _>>()
            .map(Value::Array),
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, v) in map {
                out.insert(k.clone(), render_json_value(v, ctx)?);
            }
            Ok(Value::Object(out))
        }
        other => Ok(other.clone()),
    }
}

/// Safe expression evaluator for `if_else` and `loop(while)` conditions.
pub fn eval_condition(expr: &str, ctx: &Value) -> Result<bool, String> {
    let val = eval_expr_value(expr, ctx)?;
    Ok(is_truthy(&val))
}

/// Evaluate an expression to a JSON value (used by `json_extract` or conditions).
pub fn eval_expr_value(expr: &str, ctx: &Value) -> Result<Value, String> {
    let trimmed = expr.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_EXPR_BYTES {
        return Err("Expression must be nonempty within 4096 bytes".into());
    }
    let tokens = tokenize(trimmed)?;
    let mut parser = Parser {
        tokens: &tokens,
        pos: 0,
        ctx,
        depth: 0,
    };
    let val = parser.parse_or()?;
    if parser.pos != tokens.len() {
        return Err(format!(
            "Unexpected token in expression near {:?}",
            tokens[parser.pos]
        ));
    }
    Ok(val)
}

pub fn is_truthy(val: &Value) -> bool {
    match val {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(m) => !m.is_empty(),
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Or,
    And,
    Not,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Plus,
    Minus,
    Star,
    Slash,
    LParen,
    RParen,
    Comma,
    In,
    Contains,
    StartsWith,
    EndsWith,
    Bool(bool),
    Null,
    Number(f64),
    Str(String),
    Path(String),
}

fn tokenize(input: &str) -> Result<Vec<Token>, String> {
    let bytes = input.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let ch = input[i..].chars().next().ok_or("Invalid UTF-8")?;
        if ch.is_whitespace() {
            i += ch.len_utf8();
            continue;
        }
        let rest = &input[i..];
        if rest.starts_with("||") {
            tokens.push(Token::Or);
            i += 2;
            continue;
        }
        if rest.starts_with("&&") {
            tokens.push(Token::And);
            i += 2;
            continue;
        }
        if rest.starts_with("==") {
            tokens.push(Token::Eq);
            i += 2;
            continue;
        }
        if rest.starts_with("!=") {
            tokens.push(Token::Ne);
            i += 2;
            continue;
        }
        if rest.starts_with("<=") {
            tokens.push(Token::Le);
            i += 2;
            continue;
        }
        if rest.starts_with(">=") {
            tokens.push(Token::Ge);
            i += 2;
            continue;
        }
        match ch {
            '!' => {
                tokens.push(Token::Not);
                i += 1;
            }
            '<' => {
                tokens.push(Token::Lt);
                i += 1;
            }
            '>' => {
                tokens.push(Token::Gt);
                i += 1;
            }
            '+' => {
                tokens.push(Token::Plus);
                i += 1;
            }
            '-' => {
                // Distinguish unary negative number after operator/start from binary minus.
                let unary = tokens.is_empty()
                    || matches!(
                        tokens.last(),
                        Some(
                            Token::Or
                                | Token::And
                                | Token::Not
                                | Token::Eq
                                | Token::Ne
                                | Token::Lt
                                | Token::Le
                                | Token::Gt
                                | Token::Ge
                                | Token::Plus
                                | Token::Minus
                                | Token::Star
                                | Token::Slash
                                | Token::LParen
                                | Token::Comma
                                | Token::In
                                | Token::Contains
                                | Token::StartsWith
                                | Token::EndsWith
                        )
                    );
                if unary
                    && rest[1..]
                        .chars()
                        .next()
                        .is_some_and(|d| d.is_ascii_digit())
                {
                    let (num, consumed) = read_number(rest)?;
                    tokens.push(Token::Number(num));
                    i += consumed;
                } else {
                    tokens.push(Token::Minus);
                    i += 1;
                }
            }
            '*' => {
                tokens.push(Token::Star);
                i += 1;
            }
            '/' => {
                tokens.push(Token::Slash);
                i += 1;
            }
            '(' => {
                tokens.push(Token::LParen);
                i += 1;
            }
            ')' => {
                tokens.push(Token::RParen);
                i += 1;
            }
            ',' => {
                tokens.push(Token::Comma);
                i += 1;
            }
            '\'' | '"' => {
                let quote = ch;
                let mut s = String::new();
                i += 1;
                let mut closed = false;
                while i < bytes.len() {
                    let c = input[i..].chars().next().ok_or("Invalid UTF-8")?;
                    i += c.len_utf8();
                    if c == '\\' {
                        let next = input[i..]
                            .chars()
                            .next()
                            .ok_or("Trailing escape in string literal")?;
                        i += next.len_utf8();
                        match next {
                            'n' => s.push('\n'),
                            'r' => s.push('\r'),
                            't' => s.push('\t'),
                            other => s.push(other),
                        }
                    } else if c == quote {
                        closed = true;
                        break;
                    } else {
                        s.push(c);
                    }
                }
                if !closed {
                    return Err("Unterminated string literal in expression".into());
                }
                tokens.push(Token::Str(s));
            }
            c if c.is_ascii_digit() => {
                let (num, consumed) = read_number(rest)?;
                tokens.push(Token::Number(num));
                i += consumed;
            }
            c if c.is_alphabetic() || c == '_' => {
                let mut end = 0;
                for c2 in rest.chars() {
                    if c2.is_alphanumeric() || "._:-[0123456789]".contains(c2) {
                        end += c2.len_utf8();
                    } else {
                        break;
                    }
                }
                let word = &rest[..end];
                i += end;
                match word {
                    "true" => tokens.push(Token::Bool(true)),
                    "false" => tokens.push(Token::Bool(false)),
                    "null" => tokens.push(Token::Null),
                    "in" => tokens.push(Token::In),
                    "contains" => tokens.push(Token::Contains),
                    "startsWith" => tokens.push(Token::StartsWith),
                    "endsWith" => tokens.push(Token::EndsWith),
                    "and" => tokens.push(Token::And),
                    "or" => tokens.push(Token::Or),
                    "not" => tokens.push(Token::Not),
                    _ => tokens.push(Token::Path(word.to_string())),
                }
            }
            _ => return Err(format!("Unsupported character '{ch}' in expression")),
        }
    }
    Ok(tokens)
}

fn read_number(rest: &str) -> Result<(f64, usize), String> {
    let mut end = 0;
    let mut seen_dot = false;
    for (idx, c) in rest.char_indices() {
        if idx == 0 && c == '-' {
            end = 1;
            continue;
        }
        if c.is_ascii_digit() {
            end = idx + 1;
        } else if c == '.' && !seen_dot {
            seen_dot = true;
            end = idx + 1;
        } else {
            break;
        }
    }
    let slice = &rest[..end];
    let num: f64 = slice
        .parse()
        .map_err(|_| format!("Invalid numeric literal: {slice}"))?;
    Ok((num, end))
}

struct Parser<'a> {
    tokens: &'a [Token],
    pos: usize,
    ctx: &'a Value,
    depth: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn enter(&mut self) -> Result<(), String> {
        self.depth += 1;
        if self.depth > MAX_EXPR_DEPTH {
            return Err("Expression nesting exceeds maximum depth".into());
        }
        Ok(())
    }

    fn exit(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    fn parse_or(&mut self) -> Result<Value, String> {
        self.enter()?;
        let mut left = self.parse_and()?;
        while matches!(self.peek(), Some(Token::Or)) {
            self.pos += 1;
            let right = self.parse_and()?;
            left = Value::Bool(is_truthy(&left) || is_truthy(&right));
        }
        self.exit();
        Ok(left)
    }

    fn parse_and(&mut self) -> Result<Value, String> {
        self.enter()?;
        let mut left = self.parse_cmp()?;
        while matches!(self.peek(), Some(Token::And)) {
            self.pos += 1;
            let right = self.parse_cmp()?;
            left = Value::Bool(is_truthy(&left) && is_truthy(&right));
        }
        self.exit();
        Ok(left)
    }

    fn parse_cmp(&mut self) -> Result<Value, String> {
        self.enter()?;
        let left = self.parse_add()?;
        let result = match self.peek().cloned() {
            Some(
                op @ (Token::Eq
                | Token::Ne
                | Token::Lt
                | Token::Le
                | Token::Gt
                | Token::Ge
                | Token::In
                | Token::Contains
                | Token::StartsWith
                | Token::EndsWith),
            ) => {
                self.pos += 1;
                let right = self.parse_add()?;
                Value::Bool(compare_values(&op, &left, &right)?)
            }
            _ => left,
        };
        self.exit();
        Ok(result)
    }

    fn parse_add(&mut self) -> Result<Value, String> {
        self.enter()?;
        let mut left = self.parse_mul()?;
        while let Some(op @ (Token::Plus | Token::Minus)) = self.peek().cloned() {
            self.pos += 1;
            let right = self.parse_mul()?;
            left = match (op, &left, &right) {
                (Token::Plus, Value::String(a), Value::String(b)) => {
                    Value::String(format!("{a}{b}"))
                }
                (Token::Plus, _, _) => num_op(&left, &right, |a, b| a + b)?,
                (Token::Minus, _, _) => num_op(&left, &right, |a, b| a - b)?,
                _ => unreachable!(),
            };
        }
        self.exit();
        Ok(left)
    }

    fn parse_mul(&mut self) -> Result<Value, String> {
        self.enter()?;
        let mut left = self.parse_unary()?;
        while let Some(op @ (Token::Star | Token::Slash)) = self.peek().cloned() {
            self.pos += 1;
            let right = self.parse_unary()?;
            left = match op {
                Token::Star => num_op(&left, &right, |a, b| a * b)?,
                Token::Slash => {
                    let divisor = as_f64(&right)?;
                    if divisor == 0.0 {
                        return Err("Division by zero in workflow expression".into());
                    }
                    num_op(&left, &right, |a, b| a / b)?
                }
                _ => unreachable!(),
            };
        }
        self.exit();
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<Value, String> {
        self.enter()?;
        let out = if matches!(self.peek(), Some(Token::Not)) {
            self.pos += 1;
            let val = self.parse_unary()?;
            Value::Bool(!is_truthy(&val))
        } else {
            self.parse_primary()?
        };
        self.exit();
        Ok(out)
    }

    fn parse_primary(&mut self) -> Result<Value, String> {
        self.enter()?;
        let token = self
            .peek()
            .cloned()
            .ok_or("Unexpected end of expression")?;
        self.pos += 1;
        let result = match token {
            Token::Bool(b) => Value::Bool(b),
            Token::Null => Value::Null,
            Token::Number(n) => serde_json::Number::from_f64(n)
                .map(Value::Number)
                .ok_or("Invalid floating point number")?,
            Token::Str(s) => Value::String(s),
            Token::LParen => {
                let inner = self.parse_or()?;
                if !matches!(self.peek(), Some(Token::RParen)) {
                    return Err("Missing closing ')' in expression".into());
                }
                self.pos += 1;
                inner
            }
            Token::Path(path) => {
                if matches!(self.peek(), Some(Token::LParen)) {
                    self.pos += 1;
                    let arg = self.parse_or()?;
                    if !matches!(self.peek(), Some(Token::RParen)) {
                        return Err(format!("Missing ')' after function call {path}"));
                    }
                    self.pos += 1;
                    call_builtin(&path, arg)?
                } else {
                    resolve_path(self.ctx, &path).unwrap_or(Value::Null)
                }
            }
            other => return Err(format!("Unexpected token {other:?} in expression")),
        };
        self.exit();
        Ok(result)
    }
}

fn call_builtin(name: &str, arg: Value) -> Result<Value, String> {
    match name {
        "len" => {
            let count = match &arg {
                Value::Array(a) => a.len(),
                Value::Object(m) => m.len(),
                Value::String(s) => s.chars().count(),
                _ => 0,
            };
            Ok(Value::Number((count as u64).into()))
        }
        "exists" => Ok(Value::Bool(!matches!(arg, Value::Null))),
        _ => Err(format!("Unknown expression function: {name}")),
    }
}

fn as_f64(val: &Value) -> Result<f64, String> {
    match val {
        Value::Number(n) => n.as_f64().ok_or_else(|| "Invalid number".into()),
        _ => Err("Arithmetic or numeric comparison requires numbers".into()),
    }
}

fn num_op(a: &Value, b: &Value, f: impl FnOnce(f64, f64) -> f64) -> Result<Value, String> {
    let out = f(as_f64(a)?, as_f64(b)?);
    serde_json::Number::from_f64(out)
        .map(Value::Number)
        .ok_or_else(|| "Numeric overflow in expression".into())
}

fn compare_values(op: &Token, left: &Value, right: &Value) -> Result<bool, String> {
    match op {
        Token::Eq => Ok(values_equal(left, right)),
        Token::Ne => Ok(!values_equal(left, right)),
        Token::Lt => Ok(compare_order(left, right)? < 0),
        Token::Le => Ok(compare_order(left, right)? <= 0),
        Token::Gt => Ok(compare_order(left, right)? > 0),
        Token::Ge => Ok(compare_order(left, right)? >= 0),
        Token::In => match right {
            Value::Array(items) => Ok(items.iter().any(|item| values_equal(left, item))),
            Value::String(haystack) => Ok(match left {
                Value::String(needle) => haystack.contains(needle.as_str()),
                _ => false,
            }),
            Value::Object(map) => Ok(match left {
                Value::String(key) => map.contains_key(key),
                _ => false,
            }),
            _ => Err("'in' requires an array, string, or object on the right-hand side".into()),
        },
        Token::Contains => match left {
            Value::Array(items) => Ok(items.iter().any(|item| values_equal(item, right))),
            Value::String(haystack) => Ok(match right {
                Value::String(needle) => haystack.contains(needle.as_str()),
                _ => false,
            }),
            _ => Err("'contains' requires an array or string on the left-hand side".into()),
        },
        Token::StartsWith => match (left, right) {
            (Value::String(s), Value::String(prefix)) => Ok(s.starts_with(prefix.as_str())),
            _ => Err("'startsWith' requires string operands".into()),
        },
        Token::EndsWith => match (left, right) {
            (Value::String(s), Value::String(suffix)) => Ok(s.ends_with(suffix.as_str())),
            _ => Err("'endsWith' requires string operands".into()),
        },
        _ => unreachable!(),
    }
}

fn values_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(na), Value::Number(nb)) => match (na.as_f64(), nb.as_f64()) {
            (Some(fa), Some(fb)) => (fa - fb).abs() < f64::EPSILON,
            _ => na == nb,
        },
        _ => a == b,
    }
}

fn compare_order(a: &Value, b: &Value) -> Result<i8, String> {
    match (a, b) {
        (Value::Number(na), Value::Number(nb)) => {
            let fa = na.as_f64().ok_or("Invalid number")?;
            let fb = nb.as_f64().ok_or("Invalid number")?;
            if fa < fb {
                Ok(-1)
            } else if fa > fb {
                Ok(1)
            } else {
                Ok(0)
            }
        }
        (Value::String(sa), Value::String(sb)) => Ok(match sa.cmp(sb) {
            std::cmp::Ordering::Less => -1,
            std::cmp::Ordering::Equal => 0,
            std::cmp::Ordering::Greater => 1,
        }),
        _ => Err("Ordering comparisons require two numbers or two strings".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn renders_templates_and_preserves_json_types() {
        let ctx = json!({
            "inputs": { "topic": "graphene", "limit": 5 },
            "nodes": {
                "search": {
                    "outputs": {
                        "papers": [
                            { "title": "Paper A" },
                            { "title": "Paper B" }
                        ],
                        "tags": ["a", "b"]
                    }
                }
            }
        });
        assert_eq!(
            render_template("Topic={{#inputs.topic#}}, First={{#nodes.search.outputs.papers[0].title#}}, Tags={{#nodes.search.outputs.tags | join(\", \")#}}", &ctx).unwrap(),
            "Topic=graphene, First=Paper A, Tags=a, b"
        );
        let payload = json!({
            "count": "{{#inputs.limit#}}",
            "title": "Review: {{#inputs.topic#}}"
        });
        assert_eq!(
            render_json_value(&payload, &ctx).unwrap(),
            json!({ "count": 5, "title": "Review: graphene" })
        );
    }

    #[test]
    fn evaluates_safe_branch_conditions() {
        let ctx = json!({
            "inputs": { "strict": true },
            "nodes": {
                "audit": {
                    "outputs": { "rows": 120, "missingRate": 0.02, "status": "ok" }
                }
            }
        });
        assert!(eval_condition("nodes.audit.outputs.rows >= 100 && nodes.audit.outputs.missingRate < 0.05", &ctx).unwrap());
        assert!(eval_condition("inputs.strict && nodes.audit.outputs.status == 'ok'", &ctx).unwrap());
        assert!(!eval_condition("nodes.audit.outputs.rows < 50 || !(inputs.strict)", &ctx).unwrap());
        assert!(eval_condition("len(nodes.audit.outputs.status) == 2 && nodes.audit.outputs.status startsWith 'o'", &ctx).unwrap());
    }

    #[test]
    fn extracts_referenced_nodes_accurately() {
        let ids = referenced_node_ids("{{#nodes.step-1.outputs.val#}} and {{#nodes.step_2.handoff.summary#}}", true);
        assert_eq!(ids, BTreeSet::from(["step-1".to_string(), "step_2".to_string()]));
        let expr_ids = referenced_node_ids("nodes.check-a.outputs.score > 0.8 && 'nodes.fake' != ''", false);
        assert_eq!(expr_ids, BTreeSet::from(["check-a".to_string()]));
    }
}
