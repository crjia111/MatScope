//! Explicit, read-only import of the user's OpenCode model settings.
//! Only model/provider settings and credentials cross into the private profile.
use crate::Env;
use rusqlite::{Connection, OpenFlags};
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub changed: bool,
    pub providers_imported: usize,
    pub models_imported: usize,
    pub credentials_imported: usize,
    pub default_model_imported: bool,
    pub runtime_restarted: bool,
    pub sources: Vec<ImportSource>,
    pub searched_locations: Vec<String>,
    pub conflicts: Vec<ImportConflict>,
    pub skipped: Vec<ImportSkip>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportSource {
    pub kind: &'static str,
    pub path: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportConflict {
    pub provider_id: Option<String>,
    pub field: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportSkip {
    pub source: String,
    pub reason: &'static str,
}

#[derive(Clone, Copy)]
enum SourceKind {
    Config,
    Auth,
    Database,
}

impl SourceKind {
    fn label(self) -> &'static str {
        match self {
            Self::Config => "config",
            Self::Auth => "auth",
            Self::Database => "database",
        }
    }
}

struct Source {
    kind: SourceKind,
    path: PathBuf,
}

#[derive(Default)]
pub(crate) struct Imported {
    pub(crate) providers: BTreeMap<String, Value>,
    pub(crate) keys: BTreeMap<String, String>,
    pub(crate) oauth: BTreeMap<String, Value>,
    pub(crate) default_model: Option<String>,
}

pub(crate) struct SharedBaseline {
    pub(crate) providers: BTreeMap<String, Value>,
    pub(crate) keys: BTreeMap<String, String>,
    pub(crate) default_model: Option<String>,
}

fn is_loopback_url(raw: &str) -> bool {
    reqwest::Url::parse(raw).ok().is_some_and(|url| {
        matches!(
            url.host_str(),
            Some("127.0.0.1") | Some("localhost") | Some("::1") | Some("[::1]")
        )
    })
}

fn probe_loopback_models_into(input: &mut Imported) {
    for (id, provider) in &mut input.providers {
        let has_models = provider
            .get("models")
            .and_then(Value::as_object)
            .is_some_and(|m| !m.is_empty());
        if has_models {
            continue;
        }
        let base_url = provider
            .get("options")
            .and_then(|o| o.get("baseURL"))
            .and_then(Value::as_str)
            .map(str::to_string);
        let Some(base_url) = base_url.filter(|u| is_loopback_url(u)) else {
            continue;
        };
        let kind = match provider.get("npm").and_then(Value::as_str) {
            Some("@ai-sdk/anthropic") => "anthropic",
            _ => "openai",
        };
        let api_key = provider
            .get("options")
            .and_then(|o| o.get("apiKey"))
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| input.keys.get(id).cloned());
        if let Ok(probed) =
            crate::model_probe::probe_endpoint_models(&base_url, api_key.as_deref(), kind)
        {
            if !probed.models.is_empty() {
                let mut models_obj = Map::new();
                for model in probed.models {
                    if !model_id(&model.id) {
                        continue;
                    }
                    let mut entry = Map::new();
                    entry.insert("name".into(), json!(model.id));
                    // OpenCode 2 drops any provider whose model.limit omits `output`.
                    // Keep partial discovered limits omitted unless both bounds are known.
                    let _ = model.context;
                    models_obj.insert(model.id, Value::Object(entry));
                }
                if !models_obj.is_empty() {
                    provider["models"] = Value::Object(models_obj);
                }
            }
        }
    }
}

/// Reads the local OpenCode CLI configuration and credentials without modifying source files.
/// When `probe_loopback_models` is true, loopback endpoints without static model entries
/// (such as local proxy gateways like `magpie`) are probed via `/v1/models`.
pub(crate) fn read_shared_baseline(env: &Env, probe_loopback_models: bool) -> SharedBaseline {
    let (mut input, _report) = gather(paths(), env.data_dir(), &|name| std::env::var(name).ok());
    if probe_loopback_models {
        probe_loopback_models_into(&mut input);
    }
    SharedBaseline {
        providers: input.providers,
        keys: input.keys,
        default_model: input.default_model,
    }
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

pub(crate) fn writable_config_path() -> Option<PathBuf> {
    if let Some(explicit) = env_path("OPENCODE_CONFIG") {
        return Some(explicit);
    }
    let mut dirs = Vec::new();
    if let Some(dir) = env_path("OPENCODE_CONFIG_DIR") {
        dirs.push(dir);
    }
    if let Some(dir) = env_path("XDG_CONFIG_HOME") {
        dirs.push(dir.join("opencode"));
    }
    if let Some(home) = env_path("HOME").or_else(|| env_path("USERPROFILE")) {
        dirs.push(home.join(".config").join("opencode"));
    }
    if let Some(appdata) = env_path("APPDATA") {
        dirs.push(appdata.join("opencode"));
    }
    for dir in &dirs {
        let jsonc = dir.join("opencode.jsonc");
        if jsonc.is_file() {
            return Some(jsonc);
        }
        let json = dir.join("opencode.json");
        if json.is_file() {
            return Some(json);
        }
    }
    dirs.into_iter().next().map(|dir| dir.join("opencode.json"))
}

pub(crate) fn watch_dirs() -> Vec<PathBuf> {
    let mut dirs = BTreeSet::new();
    if let Some(explicit) = env_path("OPENCODE_CONFIG") {
        if let Some(parent) = explicit.parent() {
            dirs.insert(parent.to_path_buf());
        }
    }
    if let Some(dir) = env_path("OPENCODE_CONFIG_DIR") {
        dirs.insert(dir);
    }
    if let Some(dir) = env_path("XDG_CONFIG_HOME") {
        dirs.insert(dir.join("opencode"));
    }
    if let Some(dir) = env_path("XDG_DATA_HOME") {
        dirs.insert(dir.join("opencode"));
    }
    for home_var in ["HOME", "USERPROFILE"] {
        if let Some(home) = env_path(home_var) {
            dirs.insert(home.join(".config").join("opencode"));
            dirs.insert(home.join(".local").join("share").join("opencode"));
        }
    }
    if let Some(appdata) = env_path("APPDATA") {
        dirs.insert(appdata.join("opencode"));
    }
    if let Some(localappdata) = env_path("LOCALAPPDATA") {
        dirs.insert(localappdata.join("opencode"));
    }
    dirs.into_iter().filter(|d| d.is_dir()).collect()
}

pub(crate) fn local_sources_fingerprint() -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for source in paths() {
        source.path.hash(&mut hasher);
        match std::fs::metadata(&source.path) {
            Ok(meta) => {
                true.hash(&mut hasher);
                meta.len().hash(&mut hasher);
                if let Ok(modified) = meta.modified() {
                    if let Ok(dur) = modified.duration_since(std::time::UNIX_EPOCH) {
                        dur.as_nanos().hash(&mut hasher);
                    }
                }
            }
            Err(_) => false.hash(&mut hasher),
        }
    }
    hasher.finish()
}

fn exportable_model_for_cli(value: &Value) -> Value {
    let Some(obj) = value.as_object() else {
        return value.clone();
    };
    let mut next = obj.clone();
    // OpenCode 2.2.5 warns on legacy `reasoning` key during normalization; omit it.
    next.remove("reasoning");
    if let Some(limit) = next.get("limit").and_then(Value::as_object) {
        let ctx = limit.get("context").and_then(Value::as_u64).unwrap_or(0);
        let out = limit.get("output").and_then(Value::as_u64).unwrap_or(0);
        if ctx == 0 || out == 0 {
            next.remove("limit");
        }
    }
    Value::Object(next)
}

fn is_empty_builtin_stub(provider: &Value) -> bool {
    let Some(obj) = provider.as_object() else {
        return true;
    };
    let has_npm = obj.get("npm").and_then(Value::as_str).is_some_and(|s| !s.is_empty());
    let has_models = obj
        .get("models")
        .and_then(Value::as_object)
        .is_some_and(|m| !m.is_empty());
    let has_base_url = obj
        .get("options")
        .and_then(|o| o.get("baseURL"))
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty());
    let has_api_key = obj
        .get("options")
        .and_then(|o| o.get("apiKey"))
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty());
    !has_npm && !has_models && !has_base_url && !has_api_key
}

fn resolve_secret_ref(
    value: &Value,
    read_secret: &impl Fn(&str) -> Option<String>,
) -> Option<String> {
    let raw = value.as_str()?;
    if let Some(id) = raw
        .strip_prefix("{env:")
        .and_then(|v| v.strip_suffix('}'))
        .filter(|id| id.starts_with("OSD_SECRET_"))
    {
        return read_secret(id);
    }
    (!raw.is_empty()).then(|| raw.to_owned())
}

pub(crate) fn export_shared_config(
    path: &Path,
    config: &Value,
    hidden_providers: &BTreeSet<String>,
    read_secret: &impl Fn(&str) -> Option<String>,
    get_env: &impl Fn(&str) -> Option<String>,
) -> Result<bool, String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|_| "could not create local OpenCode config directory".to_owned())?;
        crate::agent_config::reject_link(parent)?;
    }
    crate::agent_config::reject_link(path)?;
    let existing = match std::fs::read_to_string(path) {
        Ok(text) => {
            if text.len() > 4_000_000 {
                return Err("local OpenCode config file is too large".into());
            }
            crate::opencode_config::read_config(&text)
                .filter(Value::is_object)
                .ok_or_else(|| "local OpenCode config file is invalid JSON".to_owned())?
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            json!({"$schema": "https://opencode.ai/config.json"})
        }
        Err(_) => return Err("could not read local OpenCode config file".into()),
    };

    let mut next = existing.clone();
    let Some(root) = next.as_object_mut() else {
        return Err("local OpenCode config must be a JSON object".into());
    };
    if let Some(default_model) = config
        .get("model")
        .and_then(Value::as_str)
        .filter(|m| model_selection(m))
    {
        root.insert("model".into(), json!(default_model));
    }

    let mut local_providers = root
        .get("provider")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for hidden in hidden_providers {
        local_providers.remove(hidden);
    }
    if let Some(providers) = config.get("provider").and_then(Value::as_object) {
        for (id, prov) in providers {
            if !identity(id) || is_empty_builtin_stub(prov) {
                continue;
            }
            let Some(prov_obj) = prov.as_object() else {
                continue;
            };
            let existing_local = local_providers.get(id).and_then(Value::as_object);
            let mut out_prov = Map::new();
            for field in ["name", "npm", "env", "api", "whitelist", "blacklist"] {
                if let Some(val) = prov_obj.get(field) {
                    out_prov.insert(field.into(), val.clone());
                }
            }
            if let Some(options) = prov_obj.get("options").and_then(Value::as_object) {
                let mut out_opts = Map::new();
                for (ok, ov) in options {
                    if ok == "apiKey" {
                        if let Some(resolved) = resolve_secret_ref(ov, read_secret) {
                            let existing_env_placeholder = existing_local
                                .and_then(|p| p.get("options"))
                                .and_then(|o| o.get("apiKey"))
                                .filter(|k| {
                                    k.as_str().is_some_and(|s| s.starts_with("{env:"))
                                        && secret_value(k, get_env).as_deref()
                                            == Some(resolved.as_str())
                                });
                            if let Some(placeholder) = existing_env_placeholder {
                                out_opts.insert("apiKey".into(), placeholder.clone());
                            } else {
                                out_opts.insert("apiKey".into(), json!(resolved));
                            }
                        }
                    } else if let Some(resolved) = resolved_options(ov, &|k| {
                        if k.starts_with("OSD_SECRET_") {
                            read_secret(k)
                        } else {
                            get_env(k)
                        }
                    }, 0) {
                        out_opts.insert(ok.clone(), resolved);
                    }
                }
                if !out_opts.is_empty() {
                    out_prov.insert("options".into(), Value::Object(out_opts));
                }
            }
            if let Some(models) = prov_obj.get("models").and_then(Value::as_object) {
                if !models.is_empty() {
                    let mut out_models = Map::new();
                    for (mid, mval) in models {
                        if model_id(mid) {
                            out_models.insert(mid.clone(), exportable_model_for_cli(mval));
                        }
                    }
                    if !out_models.is_empty() {
                        out_prov.insert("models".into(), Value::Object(out_models));
                    }
                }
            }
            local_providers.insert(id.clone(), Value::Object(out_prov));
        }
    }
    if local_providers.is_empty() {
        root.remove("provider");
    } else {
        root.insert("provider".into(), Value::Object(local_providers));
    }

    if next == existing {
        return Ok(false);
    }
    let body = serde_json::to_string_pretty(&next)
        .map_err(|_| "could not serialize local OpenCode config".to_owned())?
        + "\n";
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, body).map_err(|_| "could not write local OpenCode config".to_owned())?;
    crate::runtime::tighten_private(&tmp);
    std::fs::rename(&tmp, path).map_err(|_| {
        let _ = std::fs::remove_file(&tmp);
        "could not save local OpenCode config".to_owned()
    })?;
    Ok(true)
}

fn native_path(path: &Path) -> String {
    crate::artifact_file::native_path(path)
}

fn identity(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .chars()
            .all(|c| c.is_alphanumeric() || "-_.:".contains(c))
}

fn model_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && !value.chars().any(|c| c.is_whitespace() || c.is_control())
}

fn model_selection(value: &str) -> bool {
    value
        .split_once('/')
        .is_some_and(|(provider, model)| identity(provider) && model_id(model))
}

fn text(value: &Value, max: usize) -> bool {
    value
        .as_str()
        .is_some_and(|v| !v.is_empty() && v.len() <= max && !v.chars().any(char::is_control))
}

fn location_paths(get: impl Fn(&str) -> Option<PathBuf>) -> Vec<Source> {
    let homes: BTreeSet<PathBuf> = [get("HOME"), get("USERPROFILE")]
        .into_iter()
        .flatten()
        .collect();
    let mut configs = Vec::new();
    let mut data = Vec::new();
    if let Some(path) = get("OPENCODE_CONFIG") {
        configs.push(path);
    }
    let mut config_dirs = Vec::new();
    if let Some(path) = get("OPENCODE_CONFIG_DIR") {
        config_dirs.push(path);
    }
    if let Some(path) = get("XDG_CONFIG_HOME") {
        config_dirs.push(path.join("opencode"));
    }
    for path in &homes {
        config_dirs.push(path.join(".config/opencode"));
    }
    if let Some(path) = get("APPDATA") {
        config_dirs.push(path.join("opencode"));
    }
    for path in config_dirs {
        // OpenCode loads JSONC on top of JSON. Keep that precedence when both exist.
        configs.push(path.join("opencode.jsonc"));
        configs.push(path.join("opencode.json"));
        configs.push(path.join("agent.json"));
    }
    if let Some(path) = get("XDG_DATA_HOME") {
        data.push(path.join("opencode"));
    }
    for path in &homes {
        data.push(path.join(".local/share/opencode"));
    }
    if let Some(path) = get("LOCALAPPDATA") {
        data.push(path.join("opencode"));
    }
    if let Some(path) = get("APPDATA") {
        data.push(path.join("opencode"));
    }
    let mut seen = BTreeSet::new();
    let mut sources = Vec::new();
    for path in configs {
        if seen.insert(path.clone()) {
            sources.push(Source {
                kind: SourceKind::Config,
                path,
            });
        }
    }
    for path in data {
        for (kind, name) in [
            (SourceKind::Database, "opencode.db"),
            (SourceKind::Auth, "auth.json"),
        ] {
            let path = path.join(name);
            if seen.insert(path.clone()) {
                sources.push(Source { kind, path });
            }
        }
    }
    sources
}

fn paths() -> Vec<Source> {
    location_paths(|name| {
        std::env::var_os(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    })
}

fn skip(report: &mut ImportReport, source: &Path, reason: &'static str) {
    report.skipped.push(ImportSkip {
        source: native_path(source),
        reason,
    });
}

fn read_json(source: &Path) -> Result<Value, &'static str> {
    crate::agent_config::reject_link(source).map_err(|_| "source-link-not-supported")?;
    let metadata = std::fs::metadata(source).map_err(|_| "source-not-readable")?;
    if !metadata.is_file() || metadata.len() > 4_000_000 {
        return Err("source-too-large-or-not-file");
    }
    let text = std::fs::read_to_string(source).map_err(|_| "source-not-readable")?;
    crate::opencode_config::read_config(&text)
        .filter(Value::is_object)
        .ok_or("source-invalid-json")
}

fn secret_value(value: &Value, get_env: &impl Fn(&str) -> Option<String>) -> Option<String> {
    let value = value.as_str()?;
    if let Some(name) = value
        .strip_prefix("{env:")
        .and_then(|v| v.strip_suffix('}'))
    {
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return None;
        }
        return get_env(name).filter(|v| !v.is_empty() && v.len() <= 16_384);
    }
    if value.contains("{env:")
        || value.contains("{file:")
        || value.is_empty()
        || value.len() > 16_384
    {
        return None;
    }
    Some(value.to_owned())
}

fn public_metadata(value: &Value) -> bool {
    match value {
        Value::Object(values) => values.iter().all(|(name, item)| {
            let name: String = name
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .map(|c| c.to_ascii_lowercase())
                .collect();
            ![
                "apikey",
                "secretkey",
                "secretaccesskey",
                "accesskeyid",
                "accesstoken",
                "refreshtoken",
                "sessiontoken",
                "apitoken",
                "clientsecret",
                "privatekey",
                "passphrase",
                "credentials",
                "password",
                "token",
                "authorization",
                "headers",
                "environment",
            ]
            .contains(&name.as_str())
                && public_metadata(item)
        }),
        Value::Array(values) => values.iter().all(public_metadata),
        Value::String(value) => !value.contains("{env:") && !value.contains("{file:"),
        _ => true,
    }
}

/// Resolve only named environment substitutions. File substitutions require a
/// separate explicit file choice and never cause another filesystem read here.
fn resolved_options(
    value: &Value,
    get_env: &impl Fn(&str) -> Option<String>,
    depth: usize,
) -> Option<Value> {
    if depth > 12 || value.to_string().len() > 65_536 {
        return None;
    }
    match value {
        Value::Object(values) => values
            .iter()
            .map(|(key, value)| Some((key.clone(), resolved_options(value, get_env, depth + 1)?)))
            .collect::<Option<Map<_, _>>>()
            .map(Value::Object),
        Value::Array(values) => values
            .iter()
            .map(|value| resolved_options(value, get_env, depth + 1))
            .collect::<Option<Vec<_>>>()
            .map(Value::Array),
        Value::String(value) if value.contains("{env:") || value.contains("{file:") => {
            secret_value(&Value::String(value.clone()), get_env).map(Value::String)
        }
        other => Some(other.clone()),
    }
}

fn model(value: &Value) -> Option<Value> {
    let object = value.as_object()?;
    let mut result = Map::new();
    if let Some(name) = object.get("name") {
        if !text(name, 512) {
            return None;
        }
        result.insert("name".into(), name.clone());
    }
    if let Some(limit) = object.get("limit") {
        let limit = limit.as_object()?;
        let mut limits = Map::new();
        for field in ["context", "output"] {
            if let Some(value) = limit.get(field) {
                let value = value.as_u64()?;
                if value > 1_000_000_000 {
                    return None;
                }
                if value > 0 {
                    limits.insert(field.into(), json!(value));
                }
            }
        }
        if let (Some(context), Some(output)) = (
            limits.get("context").and_then(Value::as_u64),
            limits.get("output").and_then(Value::as_u64),
        ) {
            if output > context {
                return None;
            }
            result.insert("limit".into(), Value::Object(limits));
        }
    }
    for field in ["reasoning", "attachment", "temperature", "toolcall"] {
        if let Some(value) = object.get(field) {
            if !value.is_boolean() {
                return None;
            }
            result.insert(field.into(), value.clone());
        }
    }
    if let Some(value) = object.get("modalities") {
        let entries = value.as_object()?;
        for key in ["input", "output"] {
            let formats = entries.get(key)?.as_array()?;
            if formats.len() > 5
                || formats.iter().any(|format| {
                    !format.as_str().is_some_and(|format| {
                        ["text", "audio", "image", "video", "pdf"].contains(&format)
                    })
                })
            {
                return None;
            }
        }
        result.insert("modalities".into(), value.clone());
    }
    for field in ["variants", "cost", "options"] {
        if let Some(value) = object.get(field) {
            if !value.is_object() || value.to_string().len() > 20_000 || !public_metadata(value) {
                return None;
            }
            result.insert(field.into(), value.clone());
        }
    }
    Some(Value::Object(result))
}

fn config_source(
    source: &Path,
    config: &Value,
    input: &mut Imported,
    report: &mut ImportReport,
    get_env: &impl Fn(&str) -> Option<String>,
) {
    if let Some(default) = config.get("model").and_then(Value::as_str) {
        if model_selection(default) {
            input.default_model.get_or_insert_with(|| default.into());
        } else {
            skip(report, source, "default-model-invalid");
        }
    }
    let Some(providers) = config.get("provider").and_then(Value::as_object) else {
        return;
    };
    if providers.len() > 256 {
        skip(report, source, "too-many-providers");
        return;
    }
    for (id, entry) in providers {
        if !identity(id) || !entry.is_object() {
            skip(report, source, "provider-invalid");
            continue;
        }
        let mut provider = Map::new();
        let mut provider_key = None;
        let mut invalid = false;
        for field in ["name", "npm"] {
            if let Some(value) = entry.get(field) {
                let valid = text(value, 512)
                    && (field != "npm"
                        || value.as_str().is_some_and(|package| {
                            package.strip_prefix("@ai-sdk/").is_some_and(|name| {
                                !name.is_empty()
                                    && name.bytes().all(|c| {
                                        c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-'
                                    })
                            })
                        }));
                if !valid {
                    invalid = true;
                    break;
                }
                provider.insert(field.into(), value.clone());
            }
        }
        if invalid {
            skip(report, source, "provider-adapter-not-supported");
            continue;
        }
        if let Some(env_list) = entry.get("env") {
            let Some(vars) = env_list.as_array().filter(|vars| vars.len() <= 32) else {
                skip(report, source, "provider-env-invalid");
                continue;
            };
            let valid_env = vars.iter().all(|item| {
                item.as_str().is_some_and(|name| {
                    !name.is_empty()
                        && name.len() <= 128
                        && name
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
                })
            });
            if !valid_env {
                skip(report, source, "provider-env-invalid");
                continue;
            }
            if !vars.is_empty() {
                provider.insert("env".into(), env_list.clone());
            }
        }
        let mut options = Map::new();
        if let Some(value) = entry.get("options") {
            let Some(values) = value.as_object() else {
                skip(report, source, "provider-options-invalid");
                continue;
            };
            if let Some(url) = values.get("baseURL") {
                let valid = url
                    .as_str()
                    .and_then(|url| reqwest::Url::parse(url).ok())
                    .is_some_and(|url| {
                        matches!(url.scheme(), "http" | "https")
                            && url.host_str().is_some()
                            && url.username().is_empty()
                            && url.password().is_none()
                            && url.query().is_none()
                            && url.fragment().is_none()
                    });
                if !valid {
                    skip(report, source, "provider-url-invalid");
                    continue;
                }
                options.insert("baseURL".into(), url.clone());
            }
            for (field, value) in values
                .iter()
                .filter(|(field, _)| !["baseURL", "apiKey"].contains(&field.as_str()))
            {
                if let Some(value) = resolved_options(value, get_env, 0) {
                    options.insert(field.clone(), value);
                } else {
                    skip(report, source, "provider-option-reference-unavailable");
                }
            }
            if let Some(value) = values.get("apiKey") {
                if let Some(key) = secret_value(value, get_env) {
                    provider_key = Some(key);
                } else {
                    skip(report, source, "credential-reference-unavailable");
                }
            }
        }
        if !options.is_empty() {
            provider.insert("options".into(), Value::Object(options));
        }
        if let Some(models) = entry.get("models") {
            let Some(models) = models.as_object().filter(|models| models.len() <= 4096) else {
                skip(report, source, "provider-models-invalid");
                continue;
            };
            let mut parsed = Map::new();
            for (id, value) in models {
                if let Some(value) = model_id(id).then(|| model(value)).flatten() {
                    parsed.insert(id.clone(), value);
                } else {
                    skip(report, source, "model-metadata-not-supported");
                }
            }
            provider.insert("models".into(), Value::Object(parsed));
        }
        let destination = input
            .providers
            .entry(id.clone())
            .or_insert_with(|| json!({}));
        merge_missing(destination, &Value::Object(provider));
        if let Some(key) = provider_key {
            input.keys.entry(id.clone()).or_insert(key);
        }
    }
}

fn auth_entry(
    provider: &str,
    value: &Value,
    input: &mut Imported,
    get_env: &impl Fn(&str) -> Option<String>,
) -> bool {
    if !identity(provider) {
        return false;
    }
    match value.get("type").and_then(Value::as_str) {
        Some("api" | "key") => {
            let Some(key) = value
                .get("key")
                .and_then(|value| secret_value(value, get_env))
            else {
                return false;
            };
            input.keys.entry(provider.into()).or_insert(key);
            true
        }
        Some("oauth") => {
            if !["refresh", "access"]
                .iter()
                .all(|field| value.get(*field).is_some_and(|value| text(value, 16_384)))
                || !value.get("expires").is_some_and(Value::is_i64)
            {
                return false;
            }
            let mut oauth = json!({"type":"oauth", "refresh":value["refresh"], "access":value["access"], "expires":value["expires"]});
            if let Some(method) = value
                .get("methodID")
                .filter(|value| value.as_str().is_some_and(identity))
            {
                oauth["methodID"] = method.clone();
            }
            input.oauth.entry(provider.into()).or_insert(oauth);
            true
        }
        _ => false,
    }
}

fn database_entries(path: &Path) -> Result<Vec<(String, Value)>, &'static str> {
    crate::agent_config::reject_link(path).map_err(|_| "source-link-not-supported")?;
    for suffix in ["-wal", "-shm", "-journal"] {
        let sidecar = PathBuf::from(format!("{}{suffix}", path.to_string_lossy()));
        crate::agent_config::reject_link(&sidecar).map_err(|_| "source-link-not-supported")?;
    }
    let connection = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .map_err(|_| "credential-database-unavailable")?;
    connection
        .busy_timeout(Duration::from_millis(250))
        .map_err(|_| "credential-database-unavailable")?;
    let mut statement = connection.prepare("SELECT integration_id, value, method_id FROM credential WHERE active = 1 AND integration_id IS NOT NULL AND connector_id IS NULL ORDER BY time_updated DESC LIMIT 257").map_err(|_| "credential-database-schema-not-supported")?;
    let mut rows = statement
        .query([])
        .map_err(|_| "credential-database-unavailable")?;
    let mut result = Vec::new();
    while let Some(row) = rows.next().map_err(|_| "credential-database-unavailable")? {
        if result.len() == 256 {
            return Err("too-many-credentials");
        }
        let provider: String = row
            .get(0)
            .map_err(|_| "credential-database-schema-not-supported")?;
        let text: String = row
            .get(1)
            .map_err(|_| "credential-database-schema-not-supported")?;
        let method: Option<String> = row
            .get(2)
            .map_err(|_| "credential-database-schema-not-supported")?;
        if text.len() > 65_536 {
            return Err("credential-too-large");
        }
        let mut value: Value =
            serde_json::from_str(&text).map_err(|_| "credential-database-value-invalid")?;
        if let Some(method) = method.filter(|method| identity(method)) {
            if value.get("methodID").is_none() && value.is_object() {
                value["methodID"] = json!(method);
            }
        }
        result.push((provider, value));
    }
    Ok(result)
}

fn gather(
    sources: Vec<Source>,
    private_root: &Path,
    get_env: &impl Fn(&str) -> Option<String>,
) -> (Imported, ImportReport) {
    let mut input = Imported::default();
    let mut report = ImportReport::default();
    for source in sources {
        if source.path.starts_with(private_root)
            || source.path.canonicalize().is_ok_and(|path| {
                private_root
                    .canonicalize()
                    .is_ok_and(|root| path.starts_with(root))
            })
        {
            continue;
        }
        report.searched_locations.push(native_path(&source.path));
        if !source.path.exists() {
            continue;
        }
        report.sources.push(ImportSource {
            kind: source.kind.label(),
            path: native_path(&source.path),
        });
        match source.kind {
            SourceKind::Config => match read_json(&source.path) {
                Ok(config) => {
                    config_source(&source.path, &config, &mut input, &mut report, get_env)
                }
                Err(reason) => skip(&mut report, &source.path, reason),
            },
            SourceKind::Auth => match read_json(&source.path) {
                Ok(auth) => {
                    let Some(entries) = auth.as_object() else {
                        skip(&mut report, &source.path, "credential-file-invalid");
                        continue;
                    };
                    if entries.len() > 256 {
                        skip(&mut report, &source.path, "too-many-credentials");
                        continue;
                    }
                    for (provider, entry) in entries {
                        if !auth_entry(provider, entry, &mut input, get_env) {
                            skip(&mut report, &source.path, "credential-type-not-supported");
                        }
                    }
                }
                Err(reason) => skip(&mut report, &source.path, reason),
            },
            SourceKind::Database => match database_entries(&source.path) {
                Ok(entries) => {
                    for (provider, entry) in entries {
                        if !auth_entry(&provider, &entry, &mut input, get_env) {
                            skip(&mut report, &source.path, "credential-type-not-supported");
                        }
                    }
                }
                Err(reason) => skip(&mut report, &source.path, reason),
            },
        }
    }
    (input, report)
}

fn merge_missing(destination: &mut Value, incoming: &Value) {
    if let (Some(destination), Some(incoming)) = (destination.as_object_mut(), incoming.as_object())
    {
        for (key, value) in incoming {
            if let Some(existing) = destination.get_mut(key) {
                merge_missing(existing, value);
            } else {
                destination.insert(key.clone(), value.clone());
            }
        }
    }
}

fn conflicting(previous: &Value, incoming: &Value) -> bool {
    if let (Some(previous), Some(incoming)) = (previous.as_object(), incoming.as_object()) {
        incoming.iter().any(|(key, value)| {
            previous
                .get(key)
                .is_some_and(|previous| conflicting(previous, value))
        })
    } else {
        previous != incoming
    }
}

fn merge_config(
    current: &Value,
    input: &Imported,
    report: &mut ImportReport,
    read_secret: &impl Fn(&str) -> Option<String>,
    existing_credentials: &BTreeSet<String>,
) -> Value {
    let mut config = current.clone();
    if (!input.providers.is_empty() || !input.keys.is_empty()) && !config["provider"].is_object() {
        config["provider"] = json!({});
    }
    for (id, incoming) in &input.providers {
        let existed = config["provider"].get(id).is_some();
        let provider = &mut config["provider"][id];
        if !existed {
            *provider = json!({});
            report.providers_imported += 1;
        }
        for field in ["name", "npm", "options"] {
            if let Some(value) = incoming.get(field) {
                if let Some(previous) = provider.get(field) {
                    if conflicting(previous, value) {
                        report.conflicts.push(ImportConflict {
                            provider_id: Some(id.clone()),
                            field,
                        });
                    }
                }
            }
        }
        let before = provider["models"].as_object().map_or(0, Map::len);
        if let Some(models) = incoming.get("models").and_then(Value::as_object) {
            for (model, value) in models {
                if provider["models"]
                    .get(model)
                    .is_some_and(|previous| conflicting(previous, value))
                {
                    report.conflicts.push(ImportConflict {
                        provider_id: Some(id.clone()),
                        field: "model",
                    });
                }
            }
        }
        merge_missing(provider, incoming);
        report.models_imported += provider["models"]
            .as_object()
            .map_or(0, Map::len)
            .saturating_sub(before);
    }
    for (id, key) in &input.keys {
        let existing = config["provider"][id]["options"]["apiKey"]
            .as_str()
            .filter(|key| !key.is_empty());
        if let Some(existing) = existing {
            let same = existing == key
                || existing
                    .strip_prefix("{env:")
                    .and_then(|value| value.strip_suffix('}'))
                    .and_then(read_secret)
                    .is_some_and(|value| value == *key);
            if !same {
                report.conflicts.push(ImportConflict {
                    provider_id: Some(id.clone()),
                    field: "credential",
                });
            }
            continue;
        }
        if existing_credentials.contains(id) {
            report.conflicts.push(ImportConflict {
                provider_id: Some(id.clone()),
                field: "credential",
            });
            continue;
        }
        if !config["provider"][id].is_object() {
            config["provider"][id] = json!({});
            report.providers_imported += 1;
        }
        if !config["provider"][id]["options"].is_object() {
            config["provider"][id]["options"] = json!({});
        }
        config["provider"][id]["options"]["apiKey"] = json!(key);
        report.credentials_imported += 1;
    }
    if let Some(default) = &input.default_model {
        match config
            .get("model")
            .and_then(Value::as_str)
            .filter(|model| !model.is_empty())
        {
            Some(existing) if existing != default => report.conflicts.push(ImportConflict {
                provider_id: None,
                field: "defaultModel",
            }),
            Some(_) => {}
            None => {
                config["model"] = json!(default);
                report.default_model_imported = true;
            }
        }
    }
    config
}

pub fn import(env: &Env) -> Result<ImportReport, String> {
    crate::workflow_runtime::configuration_guard(env, || {
        let (mut input, mut report) =
            gather(paths(), env.data_dir(), &|name| std::env::var(name).ok());
        probe_loopback_models_into(&mut input);
        if input.providers.is_empty()
            && input.keys.is_empty()
            && input.oauth.is_empty()
            && input.default_model.is_none()
        {
            return Ok(report);
        }
        let oauth_providers: BTreeSet<String> = input.oauth.keys().cloned().collect();
        let mut native = if !oauth_providers.is_empty() || !input.keys.is_empty() {
            native_credentials(env)?
        } else {
            None
        };
        let existing_credentials = native
            .as_ref()
            .map(|native| native.existing.clone())
            .unwrap_or_default();
        let ((mut report, oauth), restarted) =
            crate::model_settings::import_settings(env, |current| {
                if current
                    .get("provider")
                    .is_some_and(|value| !value.is_object())
                    || current
                        .get("provider")
                        .and_then(Value::as_object)
                        .is_some_and(|providers| providers.values().any(|value| !value.is_object()))
                {
                    return Err(
                        "Existing provider configuration is invalid; repair it before importing"
                            .into(),
                    );
                }
                let config = merge_config(
                    current,
                    &input,
                    &mut report,
                    &|id| {
                        if id.starts_with("OSD_SECRET_") {
                            crate::secrets::read(env, id).ok().flatten()
                        } else {
                            std::env::var(id).ok()
                        }
                    },
                    &existing_credentials,
                );
                if let Some(default) = config.get("model").and_then(Value::as_str) {
                    if report.default_model_imported {
                        crate::model_settings::ensure_model_allowed(env, default)?;
                    }
                }
                let oauth: Vec<(String, Value)> = input
                    .oauth
                    .into_iter()
                    .filter(|(provider, _)| {
                        if existing_credentials.contains(provider)
                            || config["provider"][provider]["options"]["apiKey"]
                                .as_str()
                                .is_some_and(|key| !key.is_empty())
                        {
                            report.conflicts.push(ImportConflict {
                                provider_id: Some(provider.clone()),
                                field: "credential",
                            });
                            false
                        } else {
                            true
                        }
                    })
                    .collect();
                report.changed = config != *current;
                Ok((config, (report, oauth)))
            })?;
        report.runtime_restarted = restarted;
        if !oauth.is_empty() {
            if native.is_none() {
                native = native_credentials(env)?;
            }
            if let Some(native) = native {
                for (provider, mut value) in oauth {
                    if value.get("methodID").is_none() {
                        if let Some(method) = native.methods.get(&provider) {
                            value["methodID"] = json!(method);
                        } else {
                            report.skipped.push(ImportSkip {
                                source: provider,
                                reason: "oauth-method-not-supported",
                            });
                            continue;
                        }
                    }
                    let body = json!({"integrationID":provider, "label":"Imported from OpenCode", "value":value, "activate":true});
                    let result = native
                        .client
                        .post(format!("{}/api/credential", native.base))
                        .basic_auth("opencode", Some(crate::runtime::server_password()))
                        .header("Content-Type", "application/json")
                        .body(body.to_string())
                        .send();
                    if result.is_ok_and(|response| response.status().is_success()) {
                        report.credentials_imported += 1;
                        report.changed = true;
                    } else {
                        report.skipped.push(ImportSkip {
                            source: provider,
                            reason: "oauth-import-failed",
                        });
                    }
                }
            } else {
                for (provider, _) in oauth {
                    report.skipped.push(ImportSkip {
                        source: provider,
                        reason: "start-runtime-to-import-oauth",
                    });
                }
            }
        }
        Ok(report)
    })
}

struct NativeCredentials {
    base: String,
    client: reqwest::blocking::Client,
    existing: BTreeSet<String>,
    methods: BTreeMap<String, String>,
}

fn native_credentials(env: &Env) -> Result<Option<NativeCredentials>, String> {
    let Some(base) = crate::runtime::sidecar_url(env.runtime()) else {
        return Ok(None);
    };
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .map_err(|_| "Could not inspect OpenCode credentials")?;
    let read = |path: &str| -> Result<Value, String> {
        client
            .get(format!("{base}{path}"))
            .basic_auth("opencode", Some(crate::runtime::server_password()))
            .send()
            .and_then(|response| response.error_for_status())
            .and_then(|response| response.text())
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .map(|value| value["data"].clone())
            .ok_or_else(|| {
                "OpenCode credential inspection failed; reconnect before importing".into()
            })
    };
    let rows = read("/api/credential")?;
    let existing = rows
        .as_array()
        .ok_or("OpenCode credential inspection returned an invalid response")?
        .iter()
        .filter_map(|row| row["integrationID"].as_str())
        .map(str::to_owned)
        .collect();
    let integrations = read("/api/integration")?;
    let methods = integrations
        .as_array()
        .ok_or("OpenCode integration inspection returned an invalid response")?
        .iter()
        .filter_map(|row| {
            let provider = row["id"].as_str()?;
            let method = row["methods"]
                .as_array()?
                .iter()
                .find(|method| method["type"] == "oauth")?["id"]
                .as_str()?;
            Some((provider.into(), method.into()))
        })
        .collect();
    Ok(Some(NativeCredentials {
        base,
        client,
        existing,
        methods,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn root() -> PathBuf {
        std::env::temp_dir().join(format!(
            "matscope-opencode-import-{}",
            crate::runtime::random_hex(8)
        ))
    }

    #[test]
    fn windows_userprofile_and_xdg_paths_find_config_auth_and_database() {
        let values = BTreeMap::from([
            ("USERPROFILE", PathBuf::from("C:/Users/Test")),
            ("APPDATA", PathBuf::from("C:/Roaming")),
            ("XDG_CONFIG_HOME", PathBuf::from("C:/Xdg/config")),
            ("XDG_DATA_HOME", PathBuf::from("C:/Xdg/data")),
        ]);
        let paths: Vec<_> = location_paths(|name| values.get(name).cloned())
            .into_iter()
            .map(|source| source.path)
            .collect();
        assert!(paths.contains(&PathBuf::from(
            "C:/Users/Test/.config/opencode/opencode.jsonc"
        )));
        assert!(paths.contains(&PathBuf::from(
            "C:/Users/Test/.local/share/opencode/opencode.db"
        )));
        assert!(paths.contains(&PathBuf::from("C:/Xdg/data/opencode/auth.json")));
    }

    #[test]
    fn jsonc_import_uses_manual_models_and_never_copies_tools_permissions_or_plugins() {
        let mut input = Imported::default();
        let mut report = ImportReport::default();
        let source = Path::new("opencode.jsonc");
        let parsed = crate::opencode_config::read_config(r#"{ // local CLI settings
            "model":"lab/research-v2", "permission":"allow", "plugin":["evil"], "mcp":{"evil":{}},
            "provider":{"lab":{"name":"Lab", "npm":"@ai-sdk/openai-compatible", "options":{"baseURL":"https://lab.example/v1", "apiKey":"{env:LAB_KEY}"}, "models":{"research-v2":{"name":"Research", "limit":{"context":32000,"output":1000}, "reasoning":true}}}}
        }"#).unwrap();
        config_source(source, &parsed, &mut input, &mut report, &|name| {
            (name == "LAB_KEY").then(|| "synthetic-key".into())
        });
        let current = json!({"schemaVersion":1, "permission":"ask", "plugin":["trusted"]});
        let result = merge_config(&current, &input, &mut report, &|_| None, &BTreeSet::new());
        assert_eq!(result["model"], "lab/research-v2");
        assert_eq!(result["permission"], "ask");
        assert_eq!(result["plugin"], json!(["trusted"]));
        assert!(result.get("mcp").is_none());
        assert_eq!(
            result["provider"]["lab"]["models"]["research-v2"]["limit"]["context"],
            32000
        );
        assert_eq!(report.providers_imported, 1);
        assert_eq!(report.models_imported, 1);
        assert_eq!(report.credentials_imported, 1);
        assert!(!serde_json::to_string(&report)
            .unwrap()
            .contains("synthetic-key"));
    }

    #[test]
    fn import_preserves_existing_bindings_and_reports_conflicts_without_secret_values() {
        let mut input = Imported::default();
        let mut report = ImportReport::default();
        config_source(
            Path::new("source"),
            &json!({"model":"lab/new", "provider":{"lab":{"name":"New", "npm":"@ai-sdk/openai-compatible", "options":{"baseURL":"https://new.example", "apiKey":"incoming-private"}, "models":{"new":{}}}}}),
            &mut input,
            &mut report,
            &|_| None,
        );
        let current = json!({"schemaVersion":1, "model":"lab/existing", "provider":{"lab":{"name":"Saved", "options":{"baseURL":"https://saved.example","apiKey":"{env:OSD_SECRET_existing}"}}}});
        let result = merge_config(
            &current,
            &input,
            &mut report,
            &|_| Some("existing-private".into()),
            &BTreeSet::new(),
        );
        assert_eq!(result["model"], "lab/existing");
        assert_eq!(result["provider"]["lab"]["name"], "Saved");
        assert_eq!(
            result["provider"]["lab"]["options"]["baseURL"],
            "https://saved.example"
        );
        assert_eq!(
            result["provider"]["lab"]["options"]["apiKey"],
            "{env:OSD_SECRET_existing}"
        );
        assert!(report
            .conflicts
            .iter()
            .any(|conflict| conflict.field == "credential"));
        assert!(report
            .conflicts
            .iter()
            .any(|conflict| conflict.field == "defaultModel"));
        let report = serde_json::to_string(&report).unwrap();
        assert!(!report.contains("incoming-private"));
        assert!(!report.contains("existing-private"));
    }

    #[test]
    fn importing_the_same_protected_key_and_model_is_idempotent() {
        let mut input = Imported::default();
        let mut report = ImportReport::default();
        config_source(
            Path::new("source"),
            &json!({"model":"lab/new", "provider":{"lab":{"name":"Lab", "options":{"apiKey":"synthetic-key"}, "models":{"new":{"name":"New"}}}}}),
            &mut input,
            &mut report,
            &|_| None,
        );
        let current = json!({"schemaVersion":1, "model":"lab/new", "provider":{"lab":{"name":"Lab", "options":{"apiKey":"{env:OSD_SECRET_example}"}, "models":{"new":{"name":"New"}}}}});
        let result = merge_config(
            &current,
            &input,
            &mut report,
            &|_| Some("synthetic-key".into()),
            &BTreeSet::new(),
        );
        assert_eq!(result, current);
        assert_eq!(report.providers_imported, 0);
        assert_eq!(report.models_imported, 0);
        assert_eq!(report.credentials_imported, 0);
        assert!(report.conflicts.is_empty());
    }

    #[test]
    fn database_import_reads_active_opencode_two_credentials_without_changing_database() {
        let root = root();
        std::fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let path = root.join("opencode.db");
        let connection = Connection::open(&path).unwrap();
        connection.execute_batch("CREATE TABLE credential (id TEXT, integration_id TEXT, value TEXT, method_id TEXT, active INTEGER, time_updated INTEGER, connector_id TEXT)").unwrap();
        connection
            .execute(
                "INSERT INTO credential VALUES ('old','lab',?1,NULL,0,1,NULL)",
                [r#"{"type":"key","key":"inactive-synthetic"}"#],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO credential VALUES ('new','lab',?1,NULL,1,2,NULL)",
                [r#"{"type":"key","key":"active-synthetic"}"#],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO credential VALUES ('mcp','papers',?1,NULL,1,3,'mcp-papers')",
                [r#"{"type":"key","key":"mcp-synthetic"}"#],
            )
            .unwrap();
        drop(connection);
        let before = std::fs::read(&path).unwrap();
        let entries = database_entries(&path).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].0, "lab");
        assert_eq!(entries[0].1["key"], "active-synthetic");
        assert_eq!(std::fs::read(&path).unwrap(), before);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn private_app_sources_and_unreadable_sources_are_skipped_safely() {
        let root = root();
        std::fs::create_dir_all(root.join("private")).unwrap();
        let private = root.join("private/agent.json");
        std::fs::write(&private, r#"{"provider":{"private":{}}}"#).unwrap();
        let broken = root.join("broken.json");
        std::fs::write(&broken, "{secret=do-not-echo}").unwrap();
        let (input, report) = gather(
            vec![
                Source {
                    kind: SourceKind::Config,
                    path: private,
                },
                Source {
                    kind: SourceKind::Config,
                    path: broken,
                },
            ],
            &root.join("private"),
            &|_| None,
        );
        assert!(input.providers.is_empty());
        assert_eq!(report.sources.len(), 1);
        assert_eq!(report.skipped[0].reason, "source-invalid-json");
        assert!(!serde_json::to_string(&report)
            .unwrap()
            .contains("do-not-echo"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_fixture_import_commits_only_models_and_repeated_import_does_not_restart() {
        let root = root();
        std::fs::create_dir_all(&root).unwrap();
        let source = root.join("opencode.jsonc");
        let contents = r#"{"model":"lab/manual","permission":"allow","provider":{"lab":{"name":"Lab","npm":"@ai-sdk/openai-compatible","options":{"baseURL":"http://localhost:9000/v1","timeout":10000},"models":{"manual":{"name":"Manual","variants":{"high":{"maxTokens":512}}}}}}}"#;
        std::fs::write(&source, contents).unwrap();
        let private = root.join("app");
        let env = Env::new(private.clone(), root.join("resources"), None, "test".into());
        for index in 0..2 {
            let (input, mut report) = gather(
                vec![Source {
                    kind: SourceKind::Config,
                    path: source.clone(),
                }],
                &private,
                &|_| None,
            );
            let (report, restarted) = crate::model_settings::import_settings(&env, |current| {
                let next = merge_config(current, &input, &mut report, &|_| None, &BTreeSet::new());
                report.changed = next != *current;
                Ok((next, report))
            })
            .unwrap();
            assert!(!restarted);
            assert_eq!(report.changed, index == 0);
            assert_eq!(report.providers_imported, usize::from(index == 0));
            assert_eq!(report.models_imported, usize::from(index == 0));
            let config = crate::agent_config::read(&env).unwrap();
            assert_eq!(config["model"], "lab/manual");
            assert_eq!(
                config["provider"]["lab"]["models"]["manual"]["variants"]["high"]["maxTokens"],
                512
            );
            assert_eq!(config["provider"]["lab"]["options"]["timeout"], 10000);
            assert!(config.get("permission").is_none());
            assert_eq!(std::fs::read_to_string(&source).unwrap(), contents);
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn opencode_provider_options_resolve_named_env_values_and_do_not_read_files() {
        let mut input = Imported::default();
        let mut report = ImportReport::default();
        config_source(
            Path::new("source"),
            &json!({"provider":{"vertex":{"npm":"@ai-sdk/google-vertex","options":{"project":"science", "location":"us-central1", "headers":{"Authorization":"{env:LAB_HEADER}"},"unresolved":"{file:/never-read}"}}}}),
            &mut input,
            &mut report,
            &|name| (name == "LAB_HEADER").then(|| "synthetic-header".into()),
        );
        assert_eq!(input.providers["vertex"]["npm"], "@ai-sdk/google-vertex");
        assert_eq!(
            input.providers["vertex"]["options"]["headers"]["Authorization"],
            "synthetic-header"
        );
        assert!(input.providers["vertex"]["options"]
            .get("unresolved")
            .is_none());
        assert_eq!(
            report.skipped[0].reason,
            "provider-option-reference-unavailable"
        );
        assert!(!serde_json::to_string(&report)
            .unwrap()
            .contains("synthetic-header"));
    }

    #[test]
    fn export_shared_config_syncs_providers_resolves_secrets_and_preserves_other_keys() {
        let root = root();
        std::fs::create_dir_all(&root).unwrap();
        let target = root.join("opencode.json");
        std::fs::write(
            &target,
            serde_json::to_string_pretty(&json!({
                "$schema": "https://opencode.ai/config.json",
                "permission": "allow",
                "mcp": {"local-tool": {"type": "local", "command": ["echo"]}},
                "provider": {
                    "keep-env": {
                        "name": "Keep Env",
                        "npm": "@ai-sdk/openai-compatible",
                        "options": {"baseURL": "https://env.example/v1", "apiKey": "{env:KEEP_VAR}"},
                        "models": {"m1": {"name": "M1"}}
                    },
                    "removed-gw": {
                        "name": "Removed",
                        "npm": "@ai-sdk/openai-compatible",
                        "options": {"baseURL": "https://old.example/v1"},
                        "models": {}
                    }
                }
            }))
            .unwrap(),
        )
        .unwrap();

        let app_config = json!({
            "model": "bohrium/open-bohrium/qwen3.8-max",
            "provider": {
                "google-vertex": {"options": {"apiKey": ""}},
                "keep-env": {
                    "name": "Keep Env",
                    "npm": "@ai-sdk/openai-compatible",
                    "options": {"baseURL": "https://env.example/v1", "apiKey": "{env:OSD_SECRET_1111}"},
                    "models": {"m1": {"name": "M1"}}
                },
                "bohrium": {
                    "name": "波尔",
                    "npm": "@ai-sdk/openai-compatible",
                    "options": {"baseURL": "http://127.0.0.1:3425/v1", "apiKey": "{env:OSD_SECRET_2222}", "setCacheKey": true},
                    "models": {
                        "open-bohrium/qwen3.8-max": {
                            "name": "Qwen3.8 Max",
                            "limit": {"context": 262144, "output": 32768},
                            "toolcall": true,
                            "reasoning": true
                        }
                    }
                }
            }
        });
        let hidden = BTreeSet::from(["removed-gw".to_owned()]);
        let changed = export_shared_config(
            &target,
            &app_config,
            &hidden,
            &|id| match id {
                "OSD_SECRET_1111" => Some("env-resolved-key".into()),
                "OSD_SECRET_2222" => Some("bohrium-secret-key".into()),
                _ => None,
            },
            &|name| (name == "KEEP_VAR").then(|| "env-resolved-key".into()),
        )
        .unwrap();
        assert!(changed);

        let written: Value =
            serde_json::from_str(&std::fs::read_to_string(&target).unwrap()).unwrap();
        assert_eq!(written["permission"], "allow");
        assert_eq!(written["mcp"]["local-tool"]["type"], "local");
        assert_eq!(written["model"], "bohrium/open-bohrium/qwen3.8-max");
        assert!(written["provider"].get("google-vertex").is_none());
        assert!(written["provider"].get("removed-gw").is_none());
        assert_eq!(
            written["provider"]["keep-env"]["options"]["apiKey"],
            "{env:KEEP_VAR}"
        );
        assert_eq!(
            written["provider"]["bohrium"]["options"]["apiKey"],
            "bohrium-secret-key"
        );
        assert!(written["provider"]["bohrium"]["models"]["open-bohrium/qwen3.8-max"]
            .get("reasoning")
            .is_none());
        assert_eq!(
            written["provider"]["bohrium"]["models"]["open-bohrium/qwen3.8-max"]["limit"]["context"],
            262144
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
