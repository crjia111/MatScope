//! Typed model settings and host-owned admission policy. No inference calls.
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::env::Env;

#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
pub struct ModelCost {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write: Option<f64>,
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Debug)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelDefinition {
    pub id: String,
    pub name: String,
    pub context: Option<u64>,
    pub output: Option<u64>,
    pub reasoning: Option<bool>,
    pub modalities: Option<Modalities>,
    pub variants: Option<BTreeMap<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toolcall: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<ModelCost>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<BTreeMap<String, Value>>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
pub struct Modalities {
    pub input: Vec<String>,
    pub output: Vec<String>,
}

#[derive(Clone, Default, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProviderDefinition {
    pub id: String,
    pub name: String,
    pub npm: String,
    #[serde(rename = "baseURL")]
    pub base_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headers: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set_cache_key: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<BTreeMap<String, Value>>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ConfiguredModel {
    #[serde(flatten)]
    pub definition: ModelDefinition,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<&'static str>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ConfiguredProvider {
    #[serde(flatten)]
    pub definition: ProviderDefinition,
    pub has_credential: bool,
    pub models: Vec<ConfiguredModel>,
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<&'static str>,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ModelReference {
    pub kind: String,
    pub id: String,
    pub model: String,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ModelSettingsSnapshot {
    pub revision: String,
    pub apply_state: String,
    pub providers: Vec<ConfiguredProvider>,
    pub disabled_models: Vec<String>,
    pub disabled_providers: Vec<String>,
    pub default_model: Option<String>,
    pub agent_models: BTreeMap<String, String>,
    pub agent_variants: BTreeMap<String, String>,
    pub references: Vec<ModelReference>,
    pub model_tests: Vec<ModelTestObservation>,
    pub share_local_config: bool,
    pub shared_sync_at: Option<u64>,
    pub hidden_shared_providers: Vec<String>,
    pub hidden_shared_models: Vec<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
pub enum ModelTestType {
    Connectivity,
    Tools,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StoredModelTest {
    configuration_fingerprint: String,
    passed: bool,
    checked_at: u64,
    error: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelTestObservation {
    pub model_id: String,
    pub test_type: ModelTestType,
    pub status: &'static str,
    pub checked_at: u64,
    pub configuration_fingerprint: String,
    pub error: Option<String>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum CredentialChange {
    Keep,
    Replace { value: String },
    Clear,
}

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum ModelSettingsChange {
    SaveProvider {
        provider: ProviderDefinition,
        credential: CredentialChange,
    },
    SaveNativeProviderJson {
        provider_id: String,
        config: Value,
        credential: CredentialChange,
    },
    SaveModel {
        provider_id: String,
        model: ModelDefinition,
    },
    SaveModels {
        provider_id: String,
        models: Vec<ModelDefinition>,
    },
    DeleteModel {
        provider_id: String,
        model_id: String,
    },
    DeleteProvider {
        provider_id: String,
    },
    SetDisabled {
        model: String,
        disabled: bool,
    },
    SetProviderDisabled {
        provider_id: String,
        disabled: bool,
    },
    SetProviderCredential {
        provider_id: String,
        credential: CredentialChange,
    },
    SetDefault {
        model: String,
    },
    SetAgent {
        agent_id: String,
        model: Option<String>,
    },
    SetAgentVariant {
        agent_id: String,
        variant: Option<String>,
    },
    SetShareLocalConfig {
        enabled: bool,
    },
    SyncShared,
    RestoreSharedProvider {
        provider_id: String,
    },
    RestoreSharedModel {
        provider_id: String,
        model_id: String,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveModelSettings {
    pub expected_revision: String,
    pub change: ModelSettingsChange,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DiscoverModelSettings {
    #[serde(rename = "baseURL")]
    pub base_url: String,
    pub kind: String,
    pub api_key: Option<String>,
    pub provider_id: Option<String>,
}

#[derive(Serialize)]
pub struct DiscoveredModel {
    pub id: String,
    pub context: Option<u64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredModelSettings {
    #[serde(rename = "baseURL")]
    pub base_url: String,
    pub models: Vec<DiscoveredModel>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Policy {
    schema_version: u64,
    disabled_models: BTreeSet<String>,
    #[serde(default)]
    disabled_providers: BTreeSet<String>,
    #[serde(default)]
    configuration_revision: Option<String>,
    #[serde(default = "saved_state")]
    apply_state: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    model_tests: BTreeMap<String, BTreeMap<ModelTestType, StoredModelTest>>,
    #[serde(default = "default_share_local_config")]
    share_local_config: bool,
    #[serde(default)]
    share_local_config_explicit: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_shared_default_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    shared_sync_at: Option<u64>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    shared_providers: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    shared_models: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    overridden_providers: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    overridden_models: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    hidden_shared_providers: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    hidden_shared_models: BTreeSet<String>,
}

fn default_share_local_config() -> bool {
    true
}

fn saved_state() -> String {
    "saved".into()
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            schema_version: 1,
            disabled_models: BTreeSet::new(),
            disabled_providers: BTreeSet::new(),
            configuration_revision: None,
            apply_state: saved_state(),
            model_tests: BTreeMap::new(),
            share_local_config: true,
            share_local_config_explicit: false,
            last_shared_default_model: None,
            shared_sync_at: None,
            shared_providers: BTreeSet::new(),
            shared_models: BTreeSet::new(),
            overridden_providers: BTreeSet::new(),
            overridden_models: BTreeSet::new(),
            hidden_shared_providers: BTreeSet::new(),
            hidden_shared_models: BTreeSet::new(),
        }
    }
}

fn policy_path(env: &Env) -> PathBuf {
    crate::agent_config::profile_dir(env).join("model-settings.json")
}

fn lock(env: &Env) -> Result<File, String> {
    let dir = crate::agent_config::profile_dir(env);
    std::fs::create_dir_all(&dir).map_err(|_| "could not create model settings directory")?;
    crate::agent_config::reject_link(&dir)?;
    let path = dir.join("model-settings.lock");
    crate::agent_config::reject_link(&path)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(|_| "could not open model settings lock")?;
    crate::runtime::tighten_private(&path);
    file.lock().map_err(|_| "could not lock model settings")?;
    Ok(file)
}

fn read_policy(env: &Env) -> Result<Policy, String> {
    let path = policy_path(env);
    crate::agent_config::reject_link(&path)?;
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Policy::default()),
        Err(_) => return Err("could not read model settings policy".into()),
    };
    if text.len() > 1_000_000 {
        return Err("model settings policy is too large".into());
    }
    let mut policy: Policy =
        serde_json::from_str(&text).map_err(|_| "model settings policy is invalid")?;
    if !policy.share_local_config_explicit && !policy.share_local_config {
        policy.share_local_config = true;
    }
    if policy.schema_version != 1
        || !["applied", "saved", "failed"].contains(&policy.apply_state.as_str())
        || policy.disabled_models.len() > 10_000
        || policy.disabled_providers.len() > 1000
        || policy.model_tests.len() > 1024
    {
        return Err("unsupported model settings policy".into());
    }
    for model in &policy.disabled_models {
        model_key(model)?;
    }
    for provider in &policy.disabled_providers {
        identity(provider, "provider id")?;
    }
    for (model, observations) in &policy.model_tests {
        model_key(model)?;
        for observation in observations.values() {
            if observation.configuration_fingerprint.len() != 64
                || !observation
                    .configuration_fingerprint
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit())
                || observation.checked_at == 0
                || observation
                    .error
                    .as_ref()
                    .is_some_and(|error| error.len() > 500)
            {
                return Err("invalid saved model test observation".into());
            }
        }
    }
    Ok(policy)
}

fn write_policy(env: &Env, policy: &Policy) -> Result<(), String> {
    let path = policy_path(env);
    crate::agent_config::reject_link(&path)?;
    crate::runtime::write_atomic(
        &path,
        &serde_json::to_string_pretty(policy)
            .map_err(|_| "could not encode model settings policy")?,
    )?;
    crate::runtime::tighten_private(&path);
    Ok(())
}

fn revision(config: &Value, policy: &Policy) -> String {
    let mut digest = Sha256::new();
    digest.update(config.to_string().as_bytes());
    digest.update(b"\n");
    for model in &policy.disabled_models {
        digest.update(model.as_bytes());
        digest.update(b"\n");
    }
    for provider in &policy.disabled_providers {
        digest.update(b"provider:");
        digest.update(provider.as_bytes());
        digest.update(b"\n");
    }
    digest.update(if policy.share_local_config {
        b"share:1\n"
    } else {
        b"share:0\n"
    });
    for provider in &policy.hidden_shared_providers {
        digest.update(b"hidden-provider:");
        digest.update(provider.as_bytes());
        digest.update(b"\n");
    }
    for model in &policy.hidden_shared_models {
        digest.update(b"hidden-model:");
        digest.update(model.as_bytes());
        digest.update(b"\n");
    }
    format!("{:x}", digest.finalize())
}

fn provider_source(policy: &Policy, provider_id: &str) -> &'static str {
    if policy.overridden_providers.contains(provider_id) {
        "overridden"
    } else if policy.shared_providers.contains(provider_id) {
        "shared"
    } else {
        "custom"
    }
}

fn model_source(policy: &Policy, model_key: &str) -> &'static str {
    if policy.overridden_models.contains(model_key) {
        "overridden"
    } else if policy.shared_models.contains(model_key) {
        "shared"
    } else {
        "custom"
    }
}

fn string_field(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned()
}

fn is_valid_npm_package(package: &str) -> bool {
    if ["@ai-sdk/openai-compatible", "@ai-sdk/openai", "@ai-sdk/anthropic", "@openrouter/ai-sdk-provider"]
        .contains(&package)
    {
        return true;
    }
    package.strip_prefix("@ai-sdk/").is_some_and(|name| {
        !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    })
}

fn custom_endpoint(value: &Value) -> bool {
    value
        .get("npm")
        .and_then(Value::as_str)
        .is_some_and(is_valid_npm_package)
        && value["options"]
            .get("baseURL")
            .and_then(Value::as_str)
            .map_or(true, |url| endpoint(url).is_ok())
}

fn policy_disables(policy: &Policy, model: &str) -> bool {
    policy.disabled_models.contains(model)
        || model
            .split_once('/')
            .is_some_and(|(provider, _)| policy.disabled_providers.contains(provider))
}

fn safe_metadata(value: &Value) -> Value {
    match value {
        Value::Object(values) => Value::Object(
            values
                .iter()
                .filter_map(|(key, item)| {
                    let label: String = key
                        .chars()
                        .filter(|c| c.is_ascii_alphanumeric())
                        .map(|c| c.to_ascii_lowercase())
                        .collect();
                    if [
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
                        "environment",
                        "headers",
                    ]
                    .contains(&label.as_str())
                    {
                        None
                    } else {
                        Some((key.clone(), safe_metadata(item)))
                    }
                })
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(safe_metadata).collect()),
        Value::String(text) if text.contains("{env:") || text.contains("{file:") => Value::Null,
        other => other.clone(),
    }
}

fn safe_headers(value: &Value) -> Option<BTreeMap<String, String>> {
    let entries = value.as_object()?;
    let filtered: BTreeMap<String, String> = entries
        .iter()
        .filter_map(|(key, val)| {
            let text = val.as_str()?;
            let lower: String = key
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .map(|c| c.to_ascii_lowercase())
                .collect();
            if ["authorization", "apikey", "secret", "token", "cookie", "password", "credential"]
                .iter()
                .any(|blocked| lower.contains(blocked))
                || text.contains("{env:")
                || text.contains("{file:")
            {
                return None;
            }
            Some((key.clone(), text.to_owned()))
        })
        .collect();
    (!filtered.is_empty()).then_some(filtered)
}

fn extra_provider_options(options: &Value) -> Option<BTreeMap<String, Value>> {
    let entries = options.as_object()?;
    let mut extras = BTreeMap::new();
    for (key, value) in entries {
        if matches!(
            key.as_str(),
            "baseURL" | "apiKey" | "headers" | "timeout" | "setCacheKey"
        ) {
            continue;
        }
        let cleaned = safe_metadata(value);
        if !cleaned.is_null() {
            extras.insert(key.clone(), cleaned);
        }
    }
    (!extras.is_empty()).then_some(extras)
}

fn definition(id: &str, value: &Value) -> ModelDefinition {
    let modalities = value
        .get("modalities")
        .and_then(|value| serde_json::from_value::<Modalities>(value.clone()).ok());
    let variants = value
        .get("variants")
        .and_then(Value::as_object)
        .map(|values| {
            values
                .iter()
                .filter(|(_, options)| options.is_object())
                .map(|(id, options)| (id.clone(), safe_metadata(options)))
                .collect()
        });
    let cost = value
        .get("cost")
        .and_then(|v| serde_json::from_value::<ModelCost>(v.clone()).ok());
    let model_options = value
        .get("options")
        .and_then(Value::as_object)
        .and_then(|values| {
            let cleaned: BTreeMap<String, Value> = values
                .iter()
                .filter_map(|(k, v)| {
                    let s = safe_metadata(v);
                    (!s.is_null()).then(|| (k.clone(), s))
                })
                .collect();
            (!cleaned.is_empty()).then_some(cleaned)
        });
    ModelDefinition {
        id: id.into(),
        name: value
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(id)
            .into(),
        context: value
            .get("limit")
            .and_then(|v| v.get("context"))
            .and_then(Value::as_u64),
        output: value
            .get("limit")
            .and_then(|v| v.get("output"))
            .and_then(Value::as_u64),
        reasoning: value.get("reasoning").and_then(Value::as_bool),
        modalities,
        variants,
        toolcall: value.get("toolcall").and_then(Value::as_bool),
        cost,
        options: model_options,
    }
}

fn snapshot(config: &Value, policy: &Policy) -> ModelSettingsSnapshot {
    snapshot_with_catalog(config, policy, &Value::Null)
}

fn snapshot_with_catalog(
    config: &Value,
    policy: &Policy,
    catalog: &Value,
) -> ModelSettingsSnapshot {
    let version = revision(config, policy);
    let providers = config
        .get("provider")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(id, entry)| {
            let options = &entry["options"];
            ConfiguredProvider {
                definition: ProviderDefinition {
                    id: id.clone(),
                    name: entry
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or(id)
                        .into(),
                    npm: string_field(entry, "npm"),
                    base_url: options
                        .get("baseURL")
                        .and_then(Value::as_str)
                        .and_then(|url| endpoint(url).ok())
                        .unwrap_or_default(),
                    headers: options.get("headers").and_then(safe_headers),
                    timeout: options.get("timeout").and_then(Value::as_u64),
                    set_cache_key: options.get("setCacheKey").and_then(Value::as_bool),
                    env: entry.get("env").and_then(Value::as_array).map(|items| {
                        items
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect()
                    }),
                    options: extra_provider_options(options),
                },
                has_credential: options
                    .get("apiKey")
                    .and_then(Value::as_str)
                    .is_some_and(|key| !key.is_empty()),
                models: entry
                    .get("models")
                    .and_then(Value::as_object)
                    .into_iter()
                    .flatten()
                    .map(|(model_id, model)| ConfiguredModel {
                        definition: definition(model_id, model),
                        source: Some(model_source(policy, &format!("{id}/{model_id}"))),
                    })
                    .collect(),
                kind: if custom_endpoint(entry) {
                    "custom"
                } else {
                    "builtin"
                },
                source: Some(provider_source(policy, id)),
            }
        })
        .collect();
    let default_model = config
        .get("model")
        .and_then(Value::as_str)
        .filter(|m| !m.is_empty())
        .map(str::to_owned);
    let agent_models: BTreeMap<String, String> = config
        .get("agent")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(id, entry)| {
            entry
                .get("model")
                .and_then(Value::as_str)
                .filter(|m| !m.is_empty())
                .map(|m| (id.clone(), m.into()))
        })
        .collect();
    let agent_variants: BTreeMap<String, String> = config
        .get("agent")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(id, entry)| {
            entry
                .get("variant")
                .and_then(Value::as_str)
                .filter(|v| !v.is_empty())
                .map(|v| (id.clone(), v.into()))
        })
        .collect();
    let mut references = Vec::new();
    if let Some(model) = &default_model {
        references.push(ModelReference {
            kind: "default".into(),
            id: "default".into(),
            model: model.clone(),
        });
    }
    for (id, model) in &agent_models {
        references.push(ModelReference {
            kind: "agent".into(),
            id: id.clone(),
            model: model.clone(),
        });
    }
    let model_tests = policy
        .model_tests
        .iter()
        .flat_map(|(model, observations)| {
            let (provider, id) = model.split_once('/').unwrap_or(("", ""));
            let fingerprint = selected_fingerprint(
                config,
                catalog,
                provider,
                id,
                policy_disables(&policy, model),
            );
            observations
                .iter()
                .map(move |(test_type, observation)| ModelTestObservation {
                    model_id: model.clone(),
                    test_type: *test_type,
                    status: if observation.configuration_fingerprint != fingerprint {
                        "stale"
                    } else if observation.passed {
                        "passed"
                    } else {
                        "failed"
                    },
                    checked_at: observation.checked_at,
                    configuration_fingerprint: observation.configuration_fingerprint.clone(),
                    error: observation.error.as_deref().map(sanitized_test_error),
                })
        })
        .collect();
    ModelSettingsSnapshot {
        revision: version.clone(),
        apply_state: if policy.configuration_revision.as_deref() == Some(&version) {
            policy.apply_state.clone()
        } else {
            saved_state()
        },
        providers,
        disabled_models: policy.disabled_models.iter().cloned().collect(),
        disabled_providers: policy.disabled_providers.iter().cloned().collect(),
        default_model,
        agent_models,
        agent_variants,
        references,
        model_tests,
        share_local_config: policy.share_local_config,
        shared_sync_at: policy.shared_sync_at,
        hidden_shared_providers: policy.hidden_shared_providers.iter().cloned().collect(),
        hidden_shared_models: policy.hidden_shared_models.iter().cloned().collect(),
    }
}

pub fn list(env: &Env) -> Result<ModelSettingsSnapshot, String> {
    let _lock = lock(env)?;
    let mut config = crate::agent_config::read(env)?;
    let mut policy = read_policy(env)?;
    let _ = sync_from_local_locked(env, &mut config, &mut policy, false);
    let mut state = snapshot_with_catalog(&config, &policy, &read_catalog(env)?);
    state.references.extend(external_references(env, false)?);
    Ok(state)
}

fn reference_roots(env: &Env) -> Result<BTreeSet<PathBuf>, String> {
    let active = crate::runtime::workspace_dir(env)?
        .canonicalize()
        .map_err(|_| "cannot inspect active workspace model references")?;
    let base = crate::runtime::base_workspace_dir(env)?
        .canonicalize()
        .map_err(|_| "cannot inspect workspace model references")?;
    let mut roots = BTreeSet::from([active, base.clone()]);
    for project in crate::project::list_projects(env)? {
        if let Ok(root) = PathBuf::from(project.path).canonicalize() {
            roots.insert(root);
        }
    }
    let sessions = base.join(crate::runtime::SESSIONS_DIR_NAME);
    if sessions.is_dir()
        && sessions
            .canonicalize()
            .is_ok_and(|path| path.starts_with(&base))
    {
        for entry in
            std::fs::read_dir(sessions).map_err(|_| "cannot inspect session model references")?
        {
            let entry = entry.map_err(|_| "cannot inspect session model references")?;
            let path = entry.path();
            if path.is_dir() {
                let root = path
                    .canonicalize()
                    .map_err(|_| "cannot resolve session model references")?;
                if root.starts_with(&base) {
                    roots.insert(root);
                }
            }
        }
    }
    if roots.len() > 4096 {
        return Err("too many workspaces to inspect model references".into());
    }
    Ok(roots)
}

fn reference_file(path: &Path) -> Result<Option<String>, String> {
    crate::agent_config::reject_link(path)?;
    match std::fs::metadata(path) {
        Ok(metadata) if metadata.is_file() && metadata.len() <= 4_000_000 => {
            std::fs::read_to_string(path)
                .map(Some)
                .map_err(|_| "cannot read workspace model references".into())
        }
        Ok(_) => Err("workspace model reference file is not a supported regular file".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err("cannot inspect workspace model reference file".into()),
    }
}

fn add_reference(
    references: &mut Vec<ModelReference>,
    kind: &str,
    id: String,
    model: &str,
) -> Result<(), String> {
    model_key(model)?;
    references.push(ModelReference {
        kind: kind.into(),
        id,
        model: model.into(),
    });
    Ok(())
}

fn workspace_references(root: &Path, references: &mut Vec<ModelReference>) -> Result<(), String> {
    let directory = root.join(".agents");
    crate::agent_config::reject_link(&directory)?;
    let path = directory.join("agent.json");
    if let Some(text) = reference_file(&path)? {
        let config: Value = serde_json::from_str(&text)
            .map_err(|_| "cannot inspect invalid workspace agent.json model references")?;
        if config["schemaVersion"] != 1 {
            return Err("unsupported workspace model reference schema".into());
        }
        if let Some(model) = config["model"].as_str() {
            add_reference(
                references,
                "workspace",
                format!("{}:default", crate::artifact_file::native_path(&path)),
                model,
            )?;
        }
        for (id, agent) in config["agent"].as_object().into_iter().flatten() {
            if let Some(model) = agent["model"].as_str() {
                add_reference(
                    references,
                    "workspace",
                    format!("{}:{id}", crate::artifact_file::native_path(&path)),
                    model,
                )?;
            }
        }
    }
    let agents = directory.join("agents");
    crate::agent_config::reject_link(&agents)?;
    if !agents.is_dir() {
        return Ok(());
    }
    let entries = std::fs::read_dir(agents)
        .map_err(|_| "cannot inspect workspace expert model references")?;
    for (index, entry) in entries.enumerate() {
        if index >= 1000 {
            return Err("too many workspace expert model references".into());
        }
        let path = entry
            .map_err(|_| "cannot inspect workspace expert model references")?
            .path();
        if path.extension().and_then(|value| value.to_str()) != Some("md") {
            continue;
        }
        let Some(text) = reference_file(&path)? else {
            continue;
        };
        let normalized = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
        let Some(header) = normalized
            .strip_prefix("---\n")
            .and_then(|text| text.split_once("\n---").map(|(header, _)| header))
        else {
            continue;
        };
        let model = if header.trim_start().starts_with('{') {
            let metadata: Value = serde_json::from_str(header)
                .map_err(|_| "cannot inspect expert JSON model metadata")?;
            metadata["model"].as_str().map(str::to_owned)
        } else {
            header
                .lines()
                .find_map(|line| line.strip_prefix("model:"))
                .map(|value| {
                    let value = value.trim();
                    if value.starts_with('"') {
                        serde_json::from_str::<String>(value)
                            .map_err(|_| "cannot inspect quoted expert model reference".to_string())
                    } else {
                        Ok(value.trim_matches('\'').to_owned())
                    }
                })
                .transpose()?
        };
        if let Some(model) = model {
            add_reference(
                references,
                "workspace",
                crate::artifact_file::native_path(&path),
                &model,
            )?;
        }
    }
    Ok(())
}

fn workflow_references(root: &Path, references: &mut Vec<ModelReference>) -> Result<(), String> {
    let directory = root.join(".openscience");
    crate::agent_config::reject_link(&directory)?;
    let path = directory.join("workflows.db");
    crate::agent_config::reject_link(&path)?;
    if !path.exists() {
        return Ok(());
    }
    for suffix in ["-wal", "-shm", "-journal"] {
        crate::agent_config::reject_link(&directory.join(format!("workflows.db{suffix}")))?;
    }
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
        | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX
        | rusqlite::OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let connection = rusqlite::Connection::open_with_flags(&path, flags)
        .map_err(|_| "cannot inspect workflow model references")?;
    connection
        .busy_timeout(Duration::from_secs(2))
        .map_err(|_| "cannot inspect workflow model references")?;
    let version: u32 = connection
        .query_row(
            "SELECT value FROM workflow_meta WHERE key='schema_version'",
            [],
            |row| row.get(0),
        )
        .map_err(|_| "cannot inspect workflow reference schema")?;
    if version != crate::workflow::SCHEMA_VERSION {
        return Err("unsupported workflow reference schema".into());
    }
    let mut drafts = connection
        .prepare("SELECT json FROM workflow_drafts LIMIT 10001")
        .map_err(|_| "cannot inspect workflow draft references")?;
    let values = drafts
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|_| "cannot inspect workflow draft references")?;
    for (index, value) in values.enumerate() {
        if index >= 10000 {
            return Err("too many workflow draft references".into());
        }
        let draft: crate::workflow::Draft =
            serde_json::from_str(&value.map_err(|_| "cannot read workflow draft reference")?)
                .map_err(|_| "invalid workflow draft reference")?;
        for node in draft.definition.nodes {
            if let crate::workflow::WorkflowNode::Agent {
                id,
                model: crate::workflow::ModelPolicy::Pinned { model_id, .. },
                ..
            } = node
            {
                add_reference(
                    references,
                    "workflow",
                    format!(
                        "{}:{}:{id}",
                        crate::artifact_file::native_path(root),
                        draft.id
                    ),
                    &model_id,
                )?;
            }
        }
    }
    let mut runs = connection
        .prepare("SELECT json FROM workflow_runs LIMIT 10001")
        .map_err(|_| "cannot inspect workflow run references")?;
    let values = runs
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|_| "cannot inspect workflow run references")?;
    for (index, value) in values.enumerate() {
        if index >= 10000 {
            return Err("too many workflow run references".into());
        }
        let run: crate::workflow::Snapshot =
            serde_json::from_str(&value.map_err(|_| "cannot read workflow run reference")?)
                .map_err(|_| "invalid workflow run reference")?;
        if matches!(
            run.status,
            crate::workflow::RunStatus::Complete
                | crate::workflow::RunStatus::Failed
                | crate::workflow::RunStatus::Cancelled
        ) {
            continue;
        }
        for node in run.nodes {
            if let Some(binding) = node.binding {
                add_reference(
                    references,
                    "workflow",
                    format!(
                        "{}:{}:{}",
                        crate::artifact_file::native_path(root),
                        run.run_id,
                        node.node.id()
                    ),
                    &binding.model_id,
                )?;
            }
        }
    }
    Ok(())
}

fn external_references(env: &Env, strict: bool) -> Result<Vec<ModelReference>, String> {
    let mut references = Vec::new();
    for root in reference_roots(env)? {
        let checked = workspace_references(&root, &mut references)
            .and_then(|()| workflow_references(&root, &mut references));
        if let Err(error) = checked {
            if strict {
                return Err(format!("Cannot safely delete a referenced model: {error}"));
            }
            crate::debug_log::append(
                env,
                &format!("Model reference inspection incomplete: {error}"),
            );
        }
    }
    Ok(references)
}

pub fn disabled_models(env: &Env) -> Result<Vec<String>, String> {
    Ok(read_policy(env)?.disabled_models.into_iter().collect())
}

pub fn ensure_model_allowed(env: &Env, model: &str) -> Result<(), String> {
    model_key(model)?;
    if policy_disables(&read_policy(env)?, model) {
        return Err(format!("Model {model} is disabled in Settings"));
    }
    Ok(())
}

/// Opaque identity for the selected model configuration. Unrelated model settings
/// do not invalidate a pinned execution. Native profile permissions are separate.
pub fn model_fingerprint(env: &Env, model: &str) -> Result<String, String> {
    model_key(model)?;
    let _lock = lock(env)?;
    let config = crate::agent_config::read(env)?;
    let policy = read_policy(env)?;
    let (provider, id) = model.split_once('/').ok_or("invalid model selection")?;
    Ok(selected_fingerprint(
        &config,
        &read_catalog(env)?,
        provider,
        id,
        policy_disables(&policy, model),
    ))
}

fn read_catalog(env: &Env) -> Result<Value, String> {
    let catalog_path = crate::model_prices::catalog_path(&crate::runtime::runtime_root(env)?);
    Ok(match std::fs::read_to_string(catalog_path) {
        Ok(text) => serde_json::from_str::<Value>(&text).map_err(|_| "model catalog is invalid")?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Value::Null,
        Err(_) => return Err("could not read model catalog".into()),
    })
}

fn sanitized_test_error(error: &str) -> String {
    let label = error.to_ascii_lowercase();
    if label.contains("timed out") || label.contains("timeout") {
        "Model test timed out".into()
    } else if label.contains("tool") {
        "Model tool compatibility test failed".into()
    } else if label.contains("policy") {
        "Trusted model test policy is unavailable".into()
    } else {
        "Model test failed; check authentication, model ID, quota, and endpoint protocol".into()
    }
}

/// Record only an explicitly requested, completed host test. This never sends a
/// model request. The caller must verify the tested fingerprint still matches
/// before recording; configuration changes invalidate saved results on read.
pub fn record_model_test(
    env: &Env,
    model_id: &str,
    test_type: &str,
    passed: bool,
    checked_at: u64,
    sanitized_error: Option<&str>,
) -> Result<(), String> {
    model_key(model_id)?;
    let kind = match test_type {
        "connectivity" => ModelTestType::Connectivity,
        "tools" => ModelTestType::Tools,
        _ => return Err("unsupported model test type".into()),
    };
    if checked_at == 0 {
        return Err("model test timestamp must be nonzero".into());
    }
    let _lock = lock(env)?;
    let config = crate::agent_config::read(env)?;
    let mut policy = read_policy(env)?;
    if !policy.model_tests.contains_key(model_id) && policy.model_tests.len() >= 1024 {
        return Err("too many saved model test observations".into());
    }
    let (provider, id) = model_id.split_once('/').ok_or("invalid model selection")?;
    let configuration_fingerprint = selected_fingerprint(
        &config,
        &read_catalog(env)?,
        provider,
        id,
        policy_disables(&policy, model_id),
    );
    let observations = policy.model_tests.entry(model_id.into()).or_default();
    if observations
        .get(&kind)
        .is_some_and(|previous| previous.checked_at > checked_at)
    {
        return Ok(());
    }
    observations.insert(
        kind,
        StoredModelTest {
            configuration_fingerprint,
            passed,
            checked_at,
            error: if passed {
                None
            } else {
                sanitized_error.map(sanitized_test_error)
            },
        },
    );
    write_policy(env, &policy)
}

fn selected_fingerprint(
    config: &Value,
    catalog: &Value,
    provider: &str,
    model: &str,
    disabled: bool,
) -> String {
    let entry = &config["provider"][provider];
    let upstream = &catalog[provider];
    let selection = json!({
        "provider": provider, "model": model, "disabled": disabled,
        "npm": entry.get("npm").or_else(|| upstream.get("npm")),
        "options": entry.get("options"), "upstreamEndpoint": upstream.get("api"),
        "definition": entry.get("models").and_then(|models| models.get(model)),
        "upstreamDefinition": upstream.get("models").and_then(|models| models.get(model)),
    });
    format!("{:x}", Sha256::digest(selection.to_string().as_bytes()))
}

/// Call only after the host has verified the loaded runtime binding revision.
pub fn acknowledge_applied(env: &Env, expected_revision: &str) -> Result<(), String> {
    let _lock = lock(env)?;
    let config = crate::agent_config::read(env)?;
    let mut policy = read_policy(env)?;
    if revision(&config, &policy) != expected_revision {
        return Err("model settings changed before runtime confirmation".into());
    }
    policy.configuration_revision = Some(expected_revision.into());
    policy.apply_state = "applied".into();
    write_policy(env, &policy)
}

fn text(value: &str, label: &str, max: usize) -> Result<(), String> {
    if value.is_empty() || value.len() > max || value.chars().any(char::is_control) {
        return Err(format!("invalid {label}"));
    }
    Ok(())
}
fn identity(value: &str, label: &str) -> Result<(), String> {
    text(value, label, 128)?;
    if value
        .chars()
        .any(|c| !(c.is_alphanumeric() || ['-', '_', '.', ':'].contains(&c)))
    {
        return Err(format!("invalid {label}"));
    }
    Ok(())
}
fn ascii_provider_id(value: &str) -> Result<(), String> {
    text(value, "provider id", 128)?;
    if !value
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.' | b':'))
    {
        return Err("custom provider id must use ASCII letters, numbers, or - _ . :".into());
    }
    Ok(())
}
fn model_id(value: &str) -> Result<(), String> {
    text(value, "model id", 256)?;
    if value.chars().any(char::is_whitespace) {
        return Err("model id cannot contain whitespace".into());
    }
    Ok(())
}
fn model_key(value: &str) -> Result<(), String> {
    text(value, "model selection", 256)?;
    let (provider, model) = value
        .split_once('/')
        .ok_or("model must be provider/model")?;
    identity(provider, "provider id")?;
    model_id(model)
}

fn endpoint(value: &str) -> Result<String, String> {
    let url = reqwest::Url::parse(value.trim()).map_err(|_| "invalid model endpoint URL")?;
    if !["http", "https"].contains(&url.scheme())
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(
            "model endpoint must be an HTTP URL without credentials, query or fragment".into(),
        );
    }
    Ok(url.to_string().trim_end_matches('/').to_owned())
}

fn validate_definition(model: &ModelDefinition) -> Result<(), String> {
    model_id(&model.id)?;
    text(&model.name, "model name", 512)?;
    for limit in [model.context, model.output].into_iter().flatten() {
        if limit == 0 || limit > 1_000_000_000 {
            return Err("model limits must be positive and at most one billion tokens".into());
        }
    }
    if model
        .context
        .is_some_and(|context| context > 0 && model.output.is_some_and(|output| output > context))
    {
        return Err("output limit exceeds context window".into());
    }
    if let Some(modalities) = &model.modalities {
        for list in [&modalities.input, &modalities.output] {
            if list.len() > 5
                || list
                    .iter()
                    .any(|m| !["text", "audio", "image", "video", "pdf"].contains(&m.as_str()))
            {
                return Err("invalid model modalities".into());
            }
        }
    }
    if let Some(variants) = &model.variants {
        if variants.len() > 50 {
            return Err("too many model variants".into());
        }
        for (id, options) in variants {
            identity(id, "model variant")?;
            if !options.is_object()
                || options.to_string().len() > 20_000
                || safe_metadata(options) != *options
            {
                return Err("model variants must contain public option objects".into());
            }
        }
    }
    if let Some(cost) = &model.cost {
        for val in [cost.input, cost.output, cost.cache_read, cost.cache_write]
            .into_iter()
            .flatten()
        {
            if !val.is_finite() || val < 0.0 || val > 1_000_000.0 {
                return Err("model costs must be non-negative finite numbers".into());
            }
        }
    }
    if let Some(options) = &model.options {
        if options.len() > 64 {
            return Err("too many model options".into());
        }
        for (k, v) in options {
            text(k, "model option key", 128)?;
            let val_json = serde_json::to_string(v).map_err(|_| "invalid model option")?;
            if val_json.len() > 20_000 || safe_metadata(v) != *v {
                return Err("model options must contain public values".into());
            }
        }
    }
    Ok(())
}

fn map(value: &mut Value) -> Result<&mut Map<String, Value>, String> {
    value
        .as_object_mut()
        .ok_or_else(|| "model configuration must be an object".into())
}
fn child<'a>(value: &'a mut Value, key: &str) -> Result<&'a mut Value, String> {
    Ok(map(value)?.entry(key).or_insert_with(|| json!({})))
}
fn provider<'a>(config: &'a mut Value, id: &str) -> Result<&'a mut Value, String> {
    identity(id, "provider id")?;
    map(child(config, "provider")?)?
        .get_mut(id)
        .ok_or_else(|| "provider is not configured; save it first".into())
}

fn reject_references(config: &Value, prefix: &str, exact: bool) -> Result<(), String> {
    let state = snapshot(config, &Policy::default());
    let references: Vec<String> = state
        .references
        .iter()
        .filter(|entry| {
            if exact {
                entry.model == prefix
            } else {
                entry.model.starts_with(prefix)
            }
        })
        .map(|entry| format!("{} {}", entry.kind, entry.id))
        .collect();
    if references.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "Model is referenced by {}; change those bindings before deleting",
            references.join(", ")
        ))
    }
}

fn now_unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn write_model_entry(models: &mut Map<String, Value>, model: &ModelDefinition) -> Result<(), String> {
    let entry = models.entry(model.id.clone()).or_insert_with(|| json!({}));
    let values = map(entry)?;
    values.insert("name".into(), json!(model.name));
    for (key, value) in [
        (
            "reasoning",
            serde_json::to_value(model.reasoning).unwrap_or(Value::Null),
        ),
        (
            "toolcall",
            serde_json::to_value(model.toolcall).unwrap_or(Value::Null),
        ),
        (
            "modalities",
            serde_json::to_value(&model.modalities).unwrap_or(Value::Null),
        ),
        (
            "variants",
            serde_json::to_value(&model.variants).unwrap_or(Value::Null),
        ),
        (
            "cost",
            serde_json::to_value(&model.cost).unwrap_or(Value::Null),
        ),
        (
            "options",
            serde_json::to_value(&model.options).unwrap_or(Value::Null),
        ),
    ] {
        if value.is_null() {
            if key != "cost" {
                values.remove(key);
            }
        } else {
            values.insert(key.into(), value);
        }
    }
    match (model.context, model.output) {
        (Some(context), Some(output)) => {
            values.insert("limit".into(), json!({ "context": context, "output": output }));
        }
        _ => {
            // OpenCode 2.2.5 drops an entire provider if limit omits either context or output.
            values.remove("limit");
        }
    }
    Ok(())
}

fn sync_shared_provider(
    config: &mut Value,
    policy: &mut Policy,
    id: &str,
    incoming: &Value,
    incoming_key: Option<&str>,
    read_secret: &impl Fn(&str) -> Option<String>,
) -> Result<(), String> {
    if policy.hidden_shared_providers.contains(id) {
        return Ok(());
    }
    let existed_before = config
        .get("provider")
        .and_then(|p| p.get(id))
        .is_some_and(Value::is_object);
    // Do not hijack a provider that already existed locally before sharing unless already tracked.
    if existed_before
        && !policy.shared_providers.contains(id)
        && !policy.overridden_providers.contains(id)
    {
        return Ok(());
    }
    policy.shared_providers.insert(id.into());
    let providers = map(child(config, "provider")?)?;
    let entry = providers.entry(id.to_owned()).or_insert_with(|| json!({}));
    let entry_obj = map(entry)?;
    if !policy.overridden_providers.contains(id) {
        for field in ["name", "npm", "env"] {
            if let Some(val) = incoming.get(field) {
                entry_obj.insert(field.into(), val.clone());
            } else {
                entry_obj.remove(field);
            }
        }
        let mut next_options = incoming
            .get("options")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        if let Some(key) = incoming_key.filter(|k| !k.is_empty()) {
            next_options
                .entry("apiKey".to_string())
                .or_insert_with(|| json!(key));
        }
        // Keep matching secret references intact to keep SyncShared idempotent.
        if let (Some(prev_key), Some(next_key)) = (
            entry_obj
                .get("options")
                .and_then(|o| o.get("apiKey"))
                .and_then(Value::as_str),
            next_options.get("apiKey").and_then(Value::as_str),
        ) {
            if let Some(var) = prev_key
                .strip_prefix("{env:")
                .and_then(|v| v.strip_suffix('}'))
            {
                if read_secret(var).as_deref() == Some(next_key) {
                    next_options.insert("apiKey".into(), json!(prev_key));
                }
            }
        }
        if next_options.is_empty() {
            entry_obj.remove("options");
        } else {
            entry_obj.insert("options".into(), Value::Object(next_options));
        }
    }
    let models_val = entry_obj.entry("models").or_insert_with(|| json!({}));
    let models_obj = map(models_val)?;
    if let Some(incoming_models) = incoming.get("models").and_then(Value::as_object) {
        for (mid, mval) in incoming_models {
            let key = format!("{id}/{mid}");
            if policy.hidden_shared_models.contains(&key) {
                continue;
            }
            policy.shared_models.insert(key.clone());
            if !policy.overridden_models.contains(&key) {
                models_obj.insert(mid.clone(), mval.clone());
            }
        }
    }
    if models_obj.is_empty() && !policy.overridden_providers.contains(id) {
        entry_obj.remove("models");
    }
    Ok(())
}

fn merge_shared_baseline(
    config: &mut Value,
    policy: &mut Policy,
    baseline: &crate::opencode_import::SharedBaseline,
    read_secret: &impl Fn(&str) -> Option<String>,
) -> Result<(), String> {
    let mut incoming_ids = BTreeSet::new();
    let mut incoming_model_keys = BTreeSet::new();
    for (id, incoming) in &baseline.providers {
        if identity(id, "provider id").is_err() {
            continue;
        }
        incoming_ids.insert(id.clone());
        if let Some(models) = incoming.get("models").and_then(Value::as_object) {
            for mid in models.keys() {
                incoming_model_keys.insert(format!("{id}/{mid}"));
            }
        }
        sync_shared_provider(
            config,
            policy,
            id,
            incoming,
            baseline.keys.get(id).map(String::as_str),
            read_secret,
        )?;
    }
    for (id, key) in &baseline.keys {
        if incoming_ids.contains(id) || identity(id, "provider id").is_err() {
            continue;
        }
        incoming_ids.insert(id.clone());
        let stub = json!({ "options": { "apiKey": key } });
        sync_shared_provider(config, policy, id, &stub, Some(key.as_str()), read_secret)?;
    }
    // Prune un-overridden shared entries that disappeared from the local OpenCode baseline.
    let stale_models: Vec<String> = policy
        .shared_models
        .iter()
        .filter(|key| !incoming_model_keys.contains(*key))
        .cloned()
        .collect();
    for key in stale_models {
        policy.shared_models.remove(&key);
        if !policy.overridden_models.contains(&key) {
            if let Some((pid, mid)) = key.split_once('/') {
                if let Some(models) = config["provider"][pid]["models"].as_object_mut() {
                    models.remove(mid);
                }
            }
        }
    }
    let stale_providers: Vec<String> = policy
        .shared_providers
        .iter()
        .filter(|id| !incoming_ids.contains(*id))
        .cloned()
        .collect();
    for id in stale_providers {
        policy.shared_providers.remove(&id);
        let prefix = format!("{id}/");
        let has_custom_models = config["provider"][&id]["models"]
            .as_object()
            .is_some_and(|m| !m.is_empty());
        if !policy.overridden_providers.contains(&id)
            && !has_custom_models
            && !policy
                .overridden_models
                .iter()
                .any(|k| k.starts_with(&prefix))
        {
            if let Some(providers) = config["provider"].as_object_mut() {
                providers.remove(&id);
            }
        }
    }
    let current_default = config
        .get("model")
        .and_then(Value::as_str)
        .filter(|m| !m.is_empty())
        .map(str::to_owned);
    if let Some(default) = &baseline.default_model {
        let baseline_changed =
            policy.last_shared_default_model.as_deref() != Some(default.as_str());
        let should_apply = current_default.is_none()
            || (policy.last_shared_default_model.is_some() && baseline_changed);
        if should_apply {
            let pid = default.split_once('/').map(|(p, _)| p).unwrap_or("");
            if !policy.hidden_shared_providers.contains(pid)
                && !policy.hidden_shared_models.contains(default)
                && !policy_disables(policy, default)
            {
                map(config)?.insert("model".into(), json!(default));
            }
        }
    }
    policy.last_shared_default_model = baseline.default_model.clone().or(current_default);
    policy.shared_sync_at = Some(now_unix_secs());
    Ok(())
}

fn disable_shared_sharing(config: &mut Value, policy: &mut Policy) {
    policy.share_local_config = false;
    let shared_models: Vec<String> = policy.shared_models.iter().cloned().collect();
    for key in shared_models {
        if !policy.overridden_models.contains(&key) {
            if let Some((pid, mid)) = key.split_once('/') {
                if let Some(models) = config["provider"][pid]["models"].as_object_mut() {
                    models.remove(mid);
                }
            }
        }
    }
    policy.shared_models.clear();
    let shared_providers: Vec<String> = policy.shared_providers.iter().cloned().collect();
    for id in shared_providers {
        let prefix = format!("{id}/");
        let has_remaining_models = config["provider"][&id]["models"]
            .as_object()
            .is_some_and(|m| !m.is_empty());
        if !policy.overridden_providers.contains(&id)
            && !has_remaining_models
            && !policy
                .overridden_models
                .iter()
                .any(|k| k.starts_with(&prefix))
        {
            if let Some(providers) = config["provider"].as_object_mut() {
                providers.remove(&id);
            }
        }
    }
    policy.shared_providers.clear();
}

fn validate_env_vars(env: &[String]) -> Result<(), String> {
    if env.len() > 32 {
        return Err("too many provider env variables".into());
    }
    for name in env {
        text(name, "env variable name", 128)?;
        if !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        {
            return Err("invalid env variable name".into());
        }
    }
    Ok(())
}

fn validate_provider_headers(headers: &BTreeMap<String, String>) -> Result<(), String> {
    if headers.len() > 32 {
        return Err("too many provider headers".into());
    }
    for (k, v) in headers {
        text(k, "header name", 128)?;
        text(v, "header value", 4096)?;
        if v.contains("{env:") || v.contains("{file:") {
            return Err("header value cannot contain unresolved runtime references".into());
        }
    }
    Ok(())
}

fn validate_public_options_map(
    options: &BTreeMap<String, Value>,
    label: &str,
) -> Result<(), String> {
    if options.len() > 64 {
        return Err(format!("too many {label}"));
    }
    for (k, v) in options {
        text(k, label, 128)?;
        let serialized = serde_json::to_string(v).map_err(|_| format!("invalid {label}"))?;
        if serialized.len() > 20_000 || safe_metadata(v) != *v {
            return Err(format!("{label} must contain public values"));
        }
    }
    Ok(())
}

fn apply_credential_change(
    options: &mut Map<String, Value>,
    credential: &CredentialChange,
) -> Result<(), String> {
    match credential {
        CredentialChange::Keep => {}
        CredentialChange::Clear => {
            options.remove("apiKey");
        }
        CredentialChange::Replace { value } => {
            text(value, "API key", 16_384)?;
            if value == "__redacted__" || value.contains("{env:") || value.contains("{file:") {
                return Err("API key replacement must be a new secret value".into());
            }
            options.insert("apiKey".into(), json!(value));
        }
    }
    Ok(())
}

fn model_definition_from_native(id: &str, value: &Value) -> Result<ModelDefinition, String> {
    let obj = value
        .as_object()
        .ok_or_else(|| format!("model {id} must be an object"))?;
    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or(id)
        .to_owned();
    let (context, output) = if let Some(limit) = obj.get("limit") {
        let limit_obj = limit
            .as_object()
            .ok_or_else(|| format!("model {id} limit must be an object"))?;
        let ctx = limit_obj
            .get("context")
            .and_then(Value::as_u64);
        let out = limit_obj
            .get("output")
            .and_then(Value::as_u64);
        if (ctx.is_some() && out.is_none()) || (ctx.is_none() && out.is_some()) {
            return Err(format!(
                "model {id} limit must specify both context and output tokens for OpenCode"
            ));
        }
        (ctx, out)
    } else {
        (None, None)
    };
    let reasoning = match obj.get("reasoning") {
        Some(v) => Some(v.as_bool().ok_or_else(|| format!("model {id} reasoning must be boolean"))?),
        None => None,
    };
    let toolcall = match obj.get("toolcall") {
        Some(v) => Some(v.as_bool().ok_or_else(|| format!("model {id} toolcall must be boolean"))?),
        None => None,
    };
    let modalities = match obj.get("modalities") {
        Some(v) => Some(
            serde_json::from_value::<Modalities>(v.clone())
                .map_err(|_| format!("invalid modalities for model {id}"))?,
        ),
        None => None,
    };
    let variants = match obj.get("variants") {
        Some(v) => {
            let map = v
                .as_object()
                .ok_or_else(|| format!("model {id} variants must be an object"))?;
            Some(map.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        }
        None => None,
    };
    let cost = match obj.get("cost") {
        Some(v) => Some(
            serde_json::from_value::<ModelCost>(v.clone())
                .map_err(|_| format!("invalid cost object for model {id}"))?,
        ),
        None => None,
    };
    let options = match obj.get("options") {
        Some(v) => {
            let map = v
                .as_object()
                .ok_or_else(|| format!("model {id} options must be an object"))?;
            Some(map.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        }
        None => None,
    };
    let def = ModelDefinition {
        id: id.to_owned(),
        name,
        context,
        output,
        reasoning,
        modalities,
        variants,
        toolcall,
        cost,
        options,
    };
    validate_definition(&def)?;
    Ok(def)
}

#[cfg(test)]
fn apply_change(
    config: &mut Value,
    policy: &mut Policy,
    change: &ModelSettingsChange,
) -> Result<bool, String> {
    apply_change_with_baseline(config, policy, change, None, &|_| None)
}

fn apply_change_with_baseline(
    config: &mut Value,
    policy: &mut Policy,
    change: &ModelSettingsChange,
    baseline: Option<&crate::opencode_import::SharedBaseline>,
    read_secret: &impl Fn(&str) -> Option<String>,
) -> Result<bool, String> {
    match change {
        ModelSettingsChange::SaveProvider {
            provider: input,
            credential,
        } => {
            identity(&input.id, "provider id")?;
            let is_new = config["provider"][&input.id].is_null();
            if is_new {
                ascii_provider_id(&input.id)?;
            }
            text(&input.name, "provider name", 512)?;
            if !is_valid_npm_package(&input.npm) {
                return Err("unsupported provider SDK package".into());
            }
            let base_url = if input.base_url.trim().is_empty() && input.npm != "@ai-sdk/openai-compatible" {
                None
            } else {
                Some(endpoint(&input.base_url)?)
            };
            if let Some(env_vars) = &input.env {
                validate_env_vars(env_vars)?;
            }
            if let Some(headers) = &input.headers {
                validate_provider_headers(headers)?;
            }
            if let Some(timeout) = input.timeout {
                if timeout == 0 || timeout > 3_600_000 {
                    return Err("provider timeout must be between 1 and 3600000 ms".into());
                }
            }
            if let Some(extra) = &input.options {
                validate_public_options_map(extra, "provider option")?;
            }
            let entry = map(child(config, "provider")?)?
                .entry(input.id.clone())
                .or_insert_with(|| json!({}));
            let values = map(entry)?;
            values.insert("name".into(), json!(input.name));
            values.insert("npm".into(), json!(input.npm));
            match &input.env {
                Some(env_vars) if !env_vars.is_empty() => {
                    values.insert("env".into(), json!(env_vars));
                }
                _ => {
                    values.remove("env");
                }
            }
            let existing_key = values
                .get("options")
                .and_then(|o| o.get("apiKey"))
                .cloned();
            let mut next_options = Map::new();
            if let Some(key) = existing_key {
                next_options.insert("apiKey".into(), key);
            }
            if let Some(url) = base_url {
                next_options.insert("baseURL".into(), json!(url));
            }
            if let Some(headers) = &input.headers {
                if !headers.is_empty() {
                    next_options.insert("headers".into(), json!(headers));
                }
            }
            if let Some(timeout) = input.timeout {
                next_options.insert("timeout".into(), json!(timeout));
            }
            if let Some(set_cache_key) = input.set_cache_key {
                next_options.insert("setCacheKey".into(), json!(set_cache_key));
            }
            if let Some(extra) = &input.options {
                for (k, v) in extra {
                    if !matches!(
                        k.as_str(),
                        "baseURL" | "apiKey" | "headers" | "timeout" | "setCacheKey"
                    ) {
                        next_options.insert(k.clone(), v.clone());
                    }
                }
            }
            apply_credential_change(&mut next_options, credential)?;
            if next_options.is_empty() {
                values.remove("options");
            } else {
                values.insert("options".into(), Value::Object(next_options));
            }
            policy.hidden_shared_providers.remove(&input.id);
            if policy.shared_providers.contains(&input.id) {
                policy.overridden_providers.insert(input.id.clone());
            }
            Ok(true)
        }
        ModelSettingsChange::SaveNativeProviderJson {
            provider_id,
            config: raw,
            credential,
        } => {
            identity(provider_id, "provider id")?;
            let is_new = config["provider"][provider_id].is_null();
            if is_new {
                ascii_provider_id(provider_id)?;
            }
            let incoming = raw
                .as_object()
                .ok_or_else(|| "native provider config must be a JSON object".to_owned())?;
            for key in incoming.keys() {
                if !matches!(
                    key.as_str(),
                    "name" | "npm" | "env" | "options" | "models" | "whitelist" | "blacklist" | "id" | "api"
                ) {
                    return Err(format!("unsupported OpenCode provider field: {key}"));
                }
            }
            let name = incoming
                .get("name")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| provider_id.clone());
            text(&name, "provider name", 512)?;
            let npm = incoming
                .get("npm")
                .and_then(Value::as_str)
                .ok_or_else(|| "OpenCode native config requires provider.npm (e.g. @ai-sdk/openai-compatible)".to_owned())?;
            if !is_valid_npm_package(npm) {
                return Err("unsupported provider SDK package".into());
            }
            let env_vars: Option<Vec<String>> = match incoming.get("env") {
                Some(v) => {
                    let list = serde_json::from_value::<Vec<String>>(v.clone())
                        .map_err(|_| "provider.env must be an array of env variable names".to_owned())?;
                    validate_env_vars(&list)?;
                    (!list.is_empty()).then_some(list)
                }
                None => None,
            };
            let mut next_options = Map::new();
            if let Some(opts) = incoming.get("options") {
                let opts_obj = opts
                    .as_object()
                    .ok_or_else(|| "provider.options must be an object".to_owned())?;
                if let Some(url_val) = opts_obj.get("baseURL") {
                    let url_str = url_val
                        .as_str()
                        .ok_or_else(|| "provider.options.baseURL must be a string".to_owned())?;
                    if !url_str.trim().is_empty() {
                        next_options.insert("baseURL".into(), json!(endpoint(url_str)?));
                    }
                }
                if let Some(headers_val) = opts_obj.get("headers") {
                    let headers_map = serde_json::from_value::<BTreeMap<String, String>>(headers_val.clone())
                        .map_err(|_| "provider.options.headers must map string keys to string values".to_owned())?;
                    validate_provider_headers(&headers_map)?;
                    if !headers_map.is_empty() {
                        next_options.insert("headers".into(), json!(headers_map));
                    }
                }
                if let Some(timeout_val) = opts_obj.get("timeout") {
                    if let Some(ms) = timeout_val.as_u64() {
                        if ms == 0 || ms > 3_600_000 {
                            return Err("provider.options.timeout must be 1..=3600000 ms".into());
                        }
                        next_options.insert("timeout".into(), json!(ms));
                    } else if timeout_val.as_bool() == Some(false) {
                        next_options.insert("timeout".into(), json!(false));
                    } else {
                        return Err("provider.options.timeout must be milliseconds or false".into());
                    }
                }
                if let Some(cache_val) = opts_obj.get("setCacheKey") {
                    let b = cache_val
                        .as_bool()
                        .ok_or_else(|| "provider.options.setCacheKey must be boolean".to_owned())?;
                    next_options.insert("setCacheKey".into(), json!(b));
                }
                let mut extra = BTreeMap::new();
                for (k, v) in opts_obj {
                    if matches!(
                        k.as_str(),
                        "baseURL" | "apiKey" | "headers" | "timeout" | "setCacheKey"
                    ) {
                        continue;
                    }
                    extra.insert(k.clone(), v.clone());
                }
                validate_public_options_map(&extra, "provider option")?;
                for (k, v) in extra {
                    next_options.insert(k, v);
                }
            }
            if npm == "@ai-sdk/openai-compatible" && !next_options.contains_key("baseURL") {
                return Err("OpenAI-compatible providers require options.baseURL".into());
            }
            let effective_cred = match credential {
                CredentialChange::Keep => {
                    match incoming
                        .get("options")
                        .and_then(|o| o.get("apiKey"))
                        .and_then(Value::as_str)
                    {
                        Some(raw_key)
                            if !raw_key.is_empty()
                                && raw_key != "__redacted__"
                                && !raw_key.starts_with("{env:OSD_SECRET_") =>
                        {
                            CredentialChange::Replace {
                                value: raw_key.to_owned(),
                            }
                        }
                        _ => CredentialChange::Keep,
                    }
                }
                other => match other {
                    CredentialChange::Keep => unreachable!(),
                    CredentialChange::Clear => CredentialChange::Clear,
                    CredentialChange::Replace { value } => CredentialChange::Replace {
                        value: value.clone(),
                    },
                },
            };
            let existing_key = config["provider"][provider_id]["options"]
                .get("apiKey")
                .cloned();
            if let Some(key) = existing_key {
                next_options.insert("apiKey".into(), key);
            }
            apply_credential_change(&mut next_options, &effective_cred)?;
            let mut next_models: Option<Map<String, Value>> = None;
            if let Some(models_val) = incoming.get("models") {
                let models_obj = models_val
                    .as_object()
                    .ok_or_else(|| "provider.models must be an object".to_owned())?;
                if models_obj.len() > 500 {
                    return Err("provider.models supports at most 500 models".into());
                }
                let mut parsed = Map::new();
                for (mid, mval) in models_obj {
                    let def = model_definition_from_native(mid, mval)?;
                    write_model_entry(&mut parsed, &def)?;
                }
                if let Some(prev_models) = config["provider"][provider_id]["models"].as_object() {
                    for removed_mid in prev_models.keys().filter(|id| !parsed.contains_key(*id)) {
                        let key = format!("{provider_id}/{removed_mid}");
                        reject_references(config, &key, true)?;
                    }
                }
                next_models = Some(parsed);
            }
            let existing_models = config["provider"][provider_id]["models"].as_object().cloned();
            let entry = map(child(config, "provider")?)?
                .entry(provider_id.clone())
                .or_insert_with(|| json!({}));
            let values = map(entry)?;
            values.insert("name".into(), json!(name));
            values.insert("npm".into(), json!(npm));
            if let Some(vars) = env_vars {
                values.insert("env".into(), json!(vars));
            } else {
                values.remove("env");
            }
            if let Some(api_url) = incoming.get("api").and_then(Value::as_str) {
                values.insert("api".into(), json!(endpoint(api_url)?));
            } else {
                values.remove("api");
            }
            if next_options.is_empty() {
                values.remove("options");
            } else {
                values.insert("options".into(), Value::Object(next_options));
            }
            if let Some(models) = next_models {
                if models.is_empty() {
                    values.remove("models");
                } else {
                    values.insert("models".into(), Value::Object(models));
                }
            } else if let Some(prev_models) = existing_models {
                values.insert("models".into(), Value::Object(prev_models));
            }
            policy.hidden_shared_providers.remove(provider_id);
            if policy.shared_providers.contains(provider_id) {
                policy.overridden_providers.insert(provider_id.clone());
            }
            Ok(true)
        }
        ModelSettingsChange::SaveModel { provider_id, model } => {
            validate_definition(model)?;
            let key = format!("{provider_id}/{}", model.id);
            model_key(&key)?;
            // OpenCode merges a provider.models override into its native adapter.
            // Do not manufacture an npm package or endpoint for a builtin provider.
            let entry = map(child(config, "provider")?)?
                .entry(provider_id.clone())
                .or_insert_with(|| json!({}));
            let models = map(child(entry, "models")?)?;
            write_model_entry(models, model)?;
            policy.hidden_shared_models.remove(&key);
            if policy.shared_models.contains(&key) {
                policy.overridden_models.insert(key);
            }
            Ok(true)
        }
        ModelSettingsChange::SaveModels {
            provider_id,
            models: incoming_models,
        } => {
            identity(provider_id, "provider id")?;
            if incoming_models.is_empty() || incoming_models.len() > 200 {
                return Err("batch save requires 1 to 200 models".into());
            }
            for model in incoming_models {
                validate_definition(model)?;
                model_key(&format!("{provider_id}/{}", model.id))?;
            }
            let entry = map(child(config, "provider")?)?
                .entry(provider_id.clone())
                .or_insert_with(|| json!({}));
            let models = map(child(entry, "models")?)?;
            for model in incoming_models {
                write_model_entry(models, model)?;
                let key = format!("{provider_id}/{}", model.id);
                policy.hidden_shared_models.remove(&key);
                if policy.shared_models.contains(&key) {
                    policy.overridden_models.insert(key);
                }
            }
            Ok(true)
        }
        ModelSettingsChange::DeleteModel {
            provider_id,
            model_id: id,
        } => {
            model_id(id)?;
            let key = format!("{provider_id}/{id}");
            reject_references(config, &key, true)?;
            let models = map(child(provider(config, provider_id)?, "models")?)?;
            if models.remove(id).is_none() {
                return Err("model is not configured".into());
            }
            policy.disabled_models.remove(&key);
            policy.overridden_models.remove(&key);
            if policy.shared_models.remove(&key) {
                policy.hidden_shared_models.insert(key);
            }
            Ok(true)
        }
        ModelSettingsChange::DeleteProvider { provider_id } => {
            identity(provider_id, "provider id")?;
            let prefix = format!("{provider_id}/");
            reject_references(config, &prefix, false)?;
            if map(child(config, "provider")?)?
                .remove(provider_id)
                .is_none()
            {
                return Err("provider is not configured".into());
            }
            policy.disabled_models.retain(|id| !id.starts_with(&prefix));
            policy.disabled_providers.remove(provider_id);
            policy.overridden_providers.remove(provider_id);
            policy
                .overridden_models
                .retain(|id| !id.starts_with(&prefix));
            policy.shared_models.retain(|id| !id.starts_with(&prefix));
            if policy.shared_providers.remove(provider_id) {
                policy.hidden_shared_providers.insert(provider_id.clone());
            }
            Ok(true)
        }
        ModelSettingsChange::SetDisabled { model, disabled } => {
            model_key(model)?;
            if *disabled {
                policy.disabled_models.insert(model.clone());
            } else {
                policy.disabled_models.remove(model);
            }
            Ok(false)
        }
        ModelSettingsChange::SetProviderDisabled {
            provider_id,
            disabled,
        } => {
            identity(provider_id, "provider id")?;
            if *disabled {
                policy.disabled_providers.insert(provider_id.clone());
            } else {
                policy.disabled_providers.remove(provider_id);
            }
            Ok(false)
        }
        ModelSettingsChange::SetProviderCredential {
            provider_id,
            credential,
        } => {
            identity(provider_id, "provider id")?;
            let entry = map(child(config, "provider")?)?
                .entry(provider_id.clone())
                .or_insert_with(|| json!({}));
            let options = map(child(entry, "options")?)?;
            apply_credential_change(options, credential)?;
            if policy.shared_providers.contains(provider_id) {
                policy.overridden_providers.insert(provider_id.clone());
            }
            Ok(true)
        }
        ModelSettingsChange::SetDefault { model } => {
            model_key(model)?;
            if policy_disables(policy, model) {
                return Err("a disabled model cannot be the default".into());
            }
            map(config)?.insert("model".into(), json!(model));
            policy.last_shared_default_model = Some(model.clone());
            Ok(true)
        }
        ModelSettingsChange::SetAgent { agent_id, model } => {
            identity(agent_id, "agent id")?;
            if let Some(model) = model {
                model_key(model)?;
                if policy_disables(policy, model) {
                    return Err("a disabled model cannot be assigned to an agent".into());
                }
            }
            let entry = map(child(config, "agent")?)?
                .entry(agent_id.clone())
                .or_insert_with(|| json!({}));
            let values = map(entry)?;
            let changed = values.get("model").and_then(Value::as_str) != model.as_deref();
            if let Some(model) = model {
                values.insert("model".into(), json!(model));
            } else {
                values.remove("model");
            }
            if changed {
                values.remove("variant");
            }
            Ok(true)
        }
        ModelSettingsChange::SetAgentVariant { agent_id, variant } => {
            identity(agent_id, "agent id")?;
            if let Some(variant) = variant {
                identity(variant, "model variant")?;
            }
            let entry = map(child(config, "agent")?)?
                .entry(agent_id.clone())
                .or_insert_with(|| json!({}));
            let values = map(entry)?;
            if let Some(variant) = variant {
                values.insert("variant".into(), json!(variant));
            } else {
                values.remove("variant");
            }
            Ok(true)
        }
        ModelSettingsChange::SetShareLocalConfig { enabled } => {
            policy.share_local_config_explicit = true;
            if *enabled {
                policy.share_local_config = true;
                if let Some(baseline) = baseline {
                    merge_shared_baseline(config, policy, baseline, read_secret)?;
                }
                Ok(true)
            } else {
                disable_shared_sharing(config, policy);
                Ok(true)
            }
        }
        ModelSettingsChange::SyncShared => {
            policy.share_local_config_explicit = true;
            policy.share_local_config = true;
            if let Some(baseline) = baseline {
                merge_shared_baseline(config, policy, baseline, read_secret)?;
            }
            Ok(true)
        }
        ModelSettingsChange::RestoreSharedProvider { provider_id } => {
            identity(provider_id, "provider id")?;
            let prefix = format!("{provider_id}/");
            policy.hidden_shared_providers.remove(provider_id);
            policy.overridden_providers.remove(provider_id);
            policy
                .hidden_shared_models
                .retain(|id| !id.starts_with(&prefix));
            policy
                .overridden_models
                .retain(|id| !id.starts_with(&prefix));
            policy.share_local_config_explicit = true;
            policy.share_local_config = true;
            if let Some(baseline) = baseline {
                merge_shared_baseline(config, policy, baseline, read_secret)?;
            }
            Ok(true)
        }
        ModelSettingsChange::RestoreSharedModel {
            provider_id,
            model_id: id,
        } => {
            let key = format!("{provider_id}/{id}");
            model_key(&key)?;
            policy.hidden_shared_models.remove(&key);
            policy.overridden_models.remove(&key);
            policy.hidden_shared_providers.remove(provider_id);
            policy.share_local_config_explicit = true;
            policy.share_local_config = true;
            if let Some(baseline) = baseline {
                merge_shared_baseline(config, policy, baseline, read_secret)?;
            }
            Ok(true)
        }
    }
}

/// The runtime catalog does not establish inference access. This guards real busy sessions.
fn ensure_runtime_idle(env: &Env) -> Result<(), String> {
    let Some(base) = crate::runtime::sidecar_url(env.runtime()) else {
        return Ok(());
    };
    inspect_active_sessions(&base)
}

fn inspect_active_sessions(base: &str) -> Result<(), String> {
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .map_err(|_| "could not inspect active model sessions")?;
    let mut cursor: Option<String> = None;
    let mut seen = BTreeSet::new();
    let mut seen_sessions = BTreeSet::new();
    let deadline = Instant::now() + Duration::from_secs(20);
    for _ in 0..100 {
        if Instant::now() > deadline {
            return Err("Model settings are busy: inspecting active sessions took too long".into());
        }
        let mut url = reqwest::Url::parse(&format!("{base}/api/session"))
            .map_err(|_| "invalid agent runtime address")?;
        {
            let mut query = url.query_pairs_mut();
            query.append_pair("limit", "200");
            if let Some(cursor) = &cursor {
                query.append_pair("cursor", cursor);
            } else {
                query.append_pair("order", "desc");
            }
        }
        let body = client
            .get(url)
            .basic_auth("opencode", Some(crate::runtime::server_password()))
            .send()
            .and_then(|r| r.error_for_status())
            .and_then(|r| r.text())
            .map_err(|_| "Model settings are busy: runtime activity could not be established")?;
        if body.len() > 4_000_000 {
            return Err("Model settings are busy: session inventory is too large".into());
        }
        let body: Value = serde_json::from_str(&body)
            .map_err(|_| "Model settings are busy: invalid session inventory")?;
        let sessions = body
            .get("data")
            .and_then(Value::as_array)
            .ok_or("Model settings are busy: invalid session inventory")?;
        if sessions.is_empty() {
            return Ok(());
        }
        let mut new_sessions = false;
        for session in sessions {
            let identity = session
                .get("id")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| session.to_string());
            new_sessions |= seen_sessions.insert(identity);
            let time = session
                .get("time")
                .and_then(Value::as_object)
                .ok_or("Model settings are busy: unknown session state")?;
            let busy = time.get("busy").and_then(Value::as_u64).unwrap_or(0);
            let idle = time.get("idle").and_then(Value::as_u64).unwrap_or(0);
            if busy > idle {
                return Err(
                    "Model settings are busy: wait for running OpenCode turns to finish".into(),
                );
            }
        }
        if !new_sessions {
            return Ok(());
        }
        cursor = body
            .get("cursor")
            .and_then(|value| value.get("next"))
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_owned);
        if cursor
            .as_ref()
            .is_some_and(|cursor| !seen.insert(cursor.clone()))
        {
            return Err("Model settings are busy: invalid session pagination".into());
        }
        if cursor.is_none() {
            return Ok(());
        }
    }
    Err("Model settings are busy: session inventory exceeded the inspection limit".into())
}

pub(crate) fn wait_ready(base: &str) -> Result<(), String> {
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(2))
        .build()
        .map_err(|_| "could not inspect restarted model runtime")?;
    let password = crate::runtime::server_password();
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let info_ok = client
            .get(format!("{base}/api/info"))
            .basic_auth("opencode", Some(password))
            .send()
            .is_ok_and(|r| r.status().is_success());
        let provider_ok = info_ok
            && client
                .get(format!("{base}/api/provider"))
                .basic_auth("opencode", Some(password))
                .send()
                .is_ok_and(|r| r.status().is_success());
        if provider_ok {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err("Model settings were saved, but the restarted runtime is not ready".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn should_push_to_local(change: &ModelSettingsChange) -> bool {
    matches!(
        change,
        ModelSettingsChange::SaveProvider { .. }
            | ModelSettingsChange::SaveNativeProviderJson { .. }
            | ModelSettingsChange::SaveModel { .. }
            | ModelSettingsChange::SaveModels { .. }
            | ModelSettingsChange::DeleteModel { .. }
            | ModelSettingsChange::DeleteProvider { .. }
            | ModelSettingsChange::SetProviderCredential { .. }
            | ModelSettingsChange::SetDefault { .. }
            | ModelSettingsChange::SetShareLocalConfig { enabled: true }
            | ModelSettingsChange::SyncShared
            | ModelSettingsChange::RestoreSharedProvider { .. }
            | ModelSettingsChange::RestoreSharedModel { .. }
    )
}

static LAST_LOCAL_PUSH_MS: AtomicU64 = AtomicU64::new(0);
static LAST_SYNCED_SOURCE_FP: Mutex<Option<u64>> = Mutex::new(None);

fn now_epoch_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn can_write_local_opencode(env: &Env) -> bool {
    std::env::var_os("OPENCODE_CONFIG").is_some()
        || std::env::var_os("OPENCODE_CONFIG_DIR").is_some()
        || (!cfg!(test) && env.version() != "test")
}

fn can_sync_local_opencode(env: &Env) -> bool {
    can_write_local_opencode(env)
}

fn push_shared_to_local(
    env: &Env,
    config: &Value,
    hidden_providers: &BTreeSet<String>,
    deleted_provider: Option<&str>,
) -> Result<(), String> {
    if !can_write_local_opencode(env) {
        return Ok(());
    }
    let Some(path) = crate::opencode_import::writable_config_path() else {
        return Ok(());
    };
    crate::debug_log::append(env, "model_settings::save pushing bidirectional sync to local opencode");
    let mut removed = hidden_providers.clone();
    if let Some(id) = deleted_provider {
        removed.insert(id.to_owned());
    }
    LAST_LOCAL_PUSH_MS.store(now_epoch_ms(), Ordering::Relaxed);
    let wrote = crate::opencode_import::export_shared_config(
        &path,
        config,
        &removed,
        &|id| crate::secrets::read(env, id).ok().flatten(),
        &|name| std::env::var(name).ok(),
    )?;
    if wrote {
        LAST_LOCAL_PUSH_MS.store(now_epoch_ms(), Ordering::Relaxed);
    }
    if let Ok(mut fp) = LAST_SYNCED_SOURCE_FP.lock() {
        *fp = Some(crate::opencode_import::local_sources_fingerprint());
    }
    Ok(())
}

/// Sync local OpenCode CLI model configuration into the app config under the
/// caller's lock when `share_local_config` is active and local sources changed.
/// Returns `true` when `config` (agent.json) actually changed.
fn sync_from_local_locked(
    env: &Env,
    config: &mut Value,
    policy: &mut Policy,
    probe_loopback: bool,
) -> Result<bool, String> {
    if !policy.share_local_config || !can_sync_local_opencode(env) {
        return Ok(false);
    }
    let fp = crate::opencode_import::local_sources_fingerprint();
    let already_checked = LAST_SYNCED_SOURCE_FP
        .lock()
        .ok()
        .and_then(|slot| *slot)
        .is_some_and(|prev| prev == fp);
    if already_checked && policy.shared_sync_at.is_some() {
        return Ok(false);
    }
    let before = config.clone();
    let before_policy = policy.clone();
    let baseline = crate::opencode_import::read_shared_baseline(env, probe_loopback);
    merge_shared_baseline(config, policy, &baseline, &|id| {
        if id.starts_with("OSD_SECRET_") {
            crate::secrets::read(env, id).ok().flatten()
        } else {
            None
        }
    })?;
    if let Ok(mut slot) = LAST_SYNCED_SOURCE_FP.lock() {
        *slot = Some(fp);
    }
    let config_changed = *config != before;
    if config_changed {
        let _ = crate::agent_config::replace_settings(env, config.clone())?;
        *config = crate::agent_config::read(env)?;
        policy.configuration_revision = Some(revision(config, policy));
        policy.apply_state = saved_state();
        write_policy(env, policy)?;
    } else if *policy != before_policy {
        write_policy(env, policy)?;
    }
    Ok(config_changed)
}

/// Sync from local OpenCode CLI config if enabled. Returns `true` when `agent.json` changed.
pub fn sync_from_local_if_enabled(env: &Env, probe_loopback: bool) -> Result<bool, String> {
    if !can_sync_local_opencode(env) {
        return Ok(false);
    }
    let _lock = lock(env)?;
    let mut config = crate::agent_config::read(env)?;
    let mut policy = read_policy(env)?;
    sync_from_local_locked(env, &mut config, &mut policy, probe_loopback)
}

/// Best-effort push of the current app `agent.json` to local OpenCode CLI when
/// bidirectional sync is active. Used by direct runtime config mutators.
pub fn push_current_to_local_if_enabled(env: &Env) {
    if !can_write_local_opencode(env) {
        return;
    }
    let Ok(_lock) = lock(env) else {
        return;
    };
    let Ok(mut policy) = read_policy(env) else {
        return;
    };
    if !policy.share_local_config {
        return;
    }
    let Ok(current) = crate::agent_config::read(env) else {
        return;
    };
    if push_shared_to_local(env, &current, &policy.hidden_shared_providers, None).is_ok() {
        if let Some(default_model) = current
            .get("model")
            .and_then(Value::as_str)
            .filter(|m| !m.is_empty())
        {
            policy.last_shared_default_model = Some(default_model.to_owned());
        }
        policy.shared_sync_at = Some(now_unix_secs());
        let _ = write_policy(env, &policy);
    }
}

#[allow(clippy::type_complexity)]
fn local_opencode_watcher() -> &'static Mutex<Option<Vec<RecommendedWatcher>>> {
    static W: OnceLock<Mutex<Option<Vec<RecommendedWatcher>>>> = OnceLock::new();
    W.get_or_init(|| Mutex::new(None))
}

/// Watch local OpenCode CLI config/auth directories and automatically sync
/// changes into the app config in real time when `share_local_config` is on.
pub fn watch_local_opencode_config(env: Env, on_changed: impl Fn() + Send + Sync + 'static) {
    if !can_sync_local_opencode(&env) {
        return;
    }
    let dirs = crate::opencode_import::watch_dirs();
    if dirs.is_empty() {
        return;
    }
    let Ok(mut slot) = local_opencode_watcher().lock() else {
        return;
    };
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let worker_env = env.clone();
    std::thread::spawn(move || {
        while rx.recv().is_ok() {
            std::thread::sleep(Duration::from_millis(350));
            while rx.try_recv().is_ok() {}
            let elapsed_since_push = now_epoch_ms().saturating_sub(LAST_LOCAL_PUSH_MS.load(Ordering::Relaxed));
            if elapsed_since_push < 1500 {
                continue;
            }
            if let Ok(mut fp) = LAST_SYNCED_SOURCE_FP.lock() {
                *fp = None;
            }
            match sync_from_local_if_enabled(&worker_env, true) {
                Ok(true) => {
                    if ensure_runtime_idle(&worker_env).is_ok() {
                        if let Ok(Some(url)) = crate::runtime::restart_sidecar_if_running(&worker_env) {
                            let _ = wait_ready(&url);
                        }
                    }
                    on_changed();
                }
                Ok(false) => {}
                Err(error) => {
                    crate::debug_log::append(
                        &worker_env,
                        &format!("local opencode watcher sync failed: {error}"),
                    );
                }
            }
        }
    });

    let mut watchers = Vec::new();
    for dir in dirs {
        let sender = tx.clone();
        let handler = move |res: notify::Result<notify::Event>| {
            let Ok(event) = res else { return };
            if matches!(event.kind, EventKind::Access(_)) {
                return;
            }
            let elapsed_since_push =
                now_epoch_ms().saturating_sub(LAST_LOCAL_PUSH_MS.load(Ordering::Relaxed));
            if elapsed_since_push < 1500 {
                return;
            }
            let relevant = event.paths.iter().any(|path| {
                path.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|name| {
                        matches!(
                            name,
                            "opencode.json" | "opencode.jsonc" | "agent.json" | "auth.json" | "opencode.db"
                        )
                    })
            });
            if relevant {
                let _ = sender.send(());
            }
        };
        if let Ok(mut watcher) = notify::recommended_watcher(handler) {
            if watcher.watch(&dir, RecursiveMode::NonRecursive).is_ok() {
                watchers.push(watcher);
            }
        }
    }
    *slot = Some(watchers);
}

fn sidecar_needs_reload(change: &ModelSettingsChange) -> bool {
    matches!(
        change,
        ModelSettingsChange::SaveProvider { .. }
            | ModelSettingsChange::SaveNativeProviderJson { .. }
            | ModelSettingsChange::SaveModel { .. }
            | ModelSettingsChange::SaveModels { .. }
            | ModelSettingsChange::DeleteModel { .. }
            | ModelSettingsChange::DeleteProvider { .. }
            | ModelSettingsChange::SetProviderCredential { .. }
            | ModelSettingsChange::SetDefault { .. }
            | ModelSettingsChange::SetAgent { .. }
            | ModelSettingsChange::SetAgentVariant { .. }
            | ModelSettingsChange::SetShareLocalConfig { .. }
            | ModelSettingsChange::SyncShared
            | ModelSettingsChange::RestoreSharedProvider { .. }
            | ModelSettingsChange::RestoreSharedModel { .. }
    )
}

fn credential_references(value: &Value) -> BTreeSet<String> {
    fn collect(value: &Value, result: &mut BTreeSet<String>) {
        match value {
            Value::String(value) => {
                if let Some(suffix) = value
                    .strip_prefix("{env:OSD_SECRET_")
                    .and_then(|v| v.strip_suffix('}'))
                {
                    if suffix.len() == 64 && suffix.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                        result.insert(format!("OSD_SECRET_{suffix}"));
                    }
                }
            }
            Value::Array(values) => {
                for value in values {
                    collect(value, result);
                }
            }
            Value::Object(values) => {
                for value in values.values() {
                    collect(value, result);
                }
            }
            _ => {}
        }
    }
    let mut result = BTreeSet::new();
    collect(value, &mut result);
    result
}

pub fn save(env: &Env, request: SaveModelSettings) -> Result<ModelSettingsSnapshot, String> {
    crate::debug_log::append(env, "model_settings::save acquiring lock");
    let _lock = lock(env)?;
    let mut config = crate::agent_config::read(env)?;
    let mut policy = read_policy(env)?;
    if revision(&config, &policy) != request.expected_revision {
        return Err("Model settings changed in another client; reload before saving".into());
    }
    match &request.change {
        ModelSettingsChange::SaveProvider { provider, .. } => {
            let current = &config["provider"][&provider.id];
            if current.is_object() && !custom_endpoint(current) {
                return Err("A builtin provider adapter cannot be replaced by an endpoint editor; edit its model overrides or credentials".into());
            }
            if current.is_null()
                && read_catalog(env)?
                    .get(&provider.id)
                    .is_some_and(Value::is_object)
            {
                return Err("This provider ID belongs to an OpenCode builtin adapter; choose a separate custom endpoint ID".into());
            }
        }
        ModelSettingsChange::SaveNativeProviderJson { provider_id, config: raw, .. } => {
            let current = &config["provider"][provider_id];
            if current.is_object() && !custom_endpoint(current) {
                return Err("A builtin provider adapter cannot be replaced by an endpoint editor; edit its model overrides or credentials".into());
            }
            if current.is_null()
                && read_catalog(env)?
                    .get(provider_id)
                    .is_some_and(Value::is_object)
            {
                return Err("This provider ID belongs to an OpenCode builtin adapter; choose a separate custom endpoint ID".into());
            }
            if let (Some(prev_models), Some(next_models)) = (
                current.get("models").and_then(Value::as_object),
                raw.get("models").and_then(Value::as_object),
            ) {
                let removed: Vec<String> = prev_models
                    .keys()
                    .filter(|mid| !next_models.contains_key(*mid))
                    .map(|mid| format!("{provider_id}/{mid}"))
                    .collect();
                if !removed.is_empty() {
                    let bound: Vec<String> = external_references(env, true)?
                        .into_iter()
                        .filter(|reference| removed.contains(&reference.model))
                        .map(|reference| format!("{} {}", reference.kind, reference.id))
                        .collect();
                    if !bound.is_empty() {
                        return Err(format!(
                            "Model is referenced by {}; change those bindings before deleting",
                            bound.join(", ")
                        ));
                    }
                }
            }
        }
        _ => {}
    }
    if let ModelSettingsChange::SaveModel { provider_id, .. }
    | ModelSettingsChange::SaveModels { provider_id, .. }
    | ModelSettingsChange::SetProviderCredential { provider_id, .. } = &request.change
    {
        if !config["provider"][provider_id].is_object() {
            validate_native_provider(env, provider_id)?;
        }
    }
    let deleting = match &request.change {
        ModelSettingsChange::DeleteModel {
            provider_id,
            model_id,
        } => Some((format!("{provider_id}/{model_id}"), true)),
        ModelSettingsChange::DeleteProvider { provider_id } => {
            Some((format!("{provider_id}/"), false))
        }
        _ => None,
    };
    if let Some((selection, exact)) = deleting {
        let bound: Vec<String> = external_references(env, true)?
            .into_iter()
            .filter(|reference| {
                if exact {
                    reference.model == selection
                } else {
                    reference.model.starts_with(&selection)
                }
            })
            .map(|reference| format!("{} {}", reference.kind, reference.id))
            .collect();
        if !bound.is_empty() {
            return Err(format!(
                "Model is referenced by {}; change those bindings before deleting",
                bound.join(", ")
            ));
        }
    }
    if let ModelSettingsChange::SetAgentVariant {
        agent_id,
        variant: Some(variant),
    } = &request.change
    {
        let model = config["agent"][agent_id]["model"]
            .as_str()
            .or_else(|| config["model"].as_str())
            .ok_or("select a configured model before choosing reasoning effort")?;
        ensure_model_allowed(env, model)?;
        validate_native_variant(env, model, variant)?;
    }
    let before = config.clone();
    let revoke_credential = match &request.change {
        ModelSettingsChange::SaveProvider {
            provider,
            credential: CredentialChange::Clear,
        } => before["provider"][&provider.id]["options"]["apiKey"]
            .as_str()
            .is_some_and(|key| !key.is_empty()),
        ModelSettingsChange::SaveNativeProviderJson {
            provider_id,
            credential: CredentialChange::Clear,
            ..
        } => before["provider"][provider_id]["options"]["apiKey"]
            .as_str()
            .is_some_and(|key| !key.is_empty()),
        ModelSettingsChange::SetProviderCredential {
            provider_id,
            credential: CredentialChange::Clear,
        } => before["provider"][provider_id]["options"]["apiKey"]
            .as_str()
            .is_some_and(|key| !key.is_empty()),
        ModelSettingsChange::DeleteProvider { provider_id } => before["provider"][provider_id]
            ["options"]["apiKey"]
            .as_str()
            .is_some_and(|key| !key.is_empty()),
        _ => false,
    };
    let baseline = match &request.change {
        ModelSettingsChange::SetShareLocalConfig { enabled: true }
        | ModelSettingsChange::SyncShared
        | ModelSettingsChange::RestoreSharedProvider { .. }
        | ModelSettingsChange::RestoreSharedModel { .. } => {
            crate::debug_log::append(env, "model_settings::save reading shared local baseline");
            Some(crate::opencode_import::read_shared_baseline(env, true))
        }
        _ => None,
    };
    let changes_config = apply_change_with_baseline(
        &mut config,
        &mut policy,
        &request.change,
        baseline.as_ref(),
        &|id| {
            if id.starts_with("OSD_SECRET_") {
                crate::secrets::read(env, id).ok().flatten()
            } else {
                None
            }
        },
    )?;
    let config_changed = changes_config && config != before;
    if config_changed {
        crate::debug_log::append(env, "model_settings::save checking active runtime sessions");
        ensure_runtime_idle(env)?;
    }
    let new_secrets = if config_changed {
        crate::debug_log::append(env, "model_settings::save writing agent config");
        crate::agent_config::replace_settings(env, config)?
    } else {
        false
    };
    let current = crate::agent_config::read(env)?;
    if policy.share_local_config && should_push_to_local(&request.change) {
        let deleted_provider = match &request.change {
            ModelSettingsChange::DeleteProvider { provider_id } => Some(provider_id.as_str()),
            _ => None,
        };
        push_shared_to_local(env, &current, &policy.hidden_shared_providers, deleted_provider)?;
        policy.shared_sync_at = Some(now_unix_secs());
    }
    policy.configuration_revision = Some(revision(&current, &policy));
    policy.apply_state = if config_changed {
        saved_state()
    } else {
        "applied".into()
    };
    write_policy(env, &policy)?;
    let reload_runtime =
        new_secrets || revoke_credential || (config_changed && sidecar_needs_reload(&request.change));
    if reload_runtime {
        crate::debug_log::append(env, "model_settings::save reloading sidecar if running");
        match crate::runtime::restart_sidecar_if_running(env).and_then(|url| {
            if let Some(url) = url {
                wait_ready(&url)?;
                Ok(true)
            } else {
                Ok(false)
            }
        }) {
            Ok(true) => {
                policy.apply_state = "applied".into();
                write_policy(env, &policy)?;
            }
            Ok(false) => {}
            Err(error) => {
                policy.apply_state = "failed".into();
                write_policy(env, &policy)?;
                return Err(error);
            }
        }
    }
    let retained = credential_references(&current);
    for obsolete in credential_references(&before).difference(&retained) {
        crate::secrets::delete(env, obsolete).map_err(|_| "Model settings were saved, but an obsolete credential could not be removed from the OS credential store")?;
    }
    let mut state = snapshot_with_catalog(&current, &policy, &read_catalog(env)?);
    state.references.extend(external_references(env, false)?);
    Ok(state)
}

fn validate_native_provider(env: &Env, provider_id: &str) -> Result<(), String> {
    identity(provider_id, "provider id")?;
    if read_catalog(env)?
        .get(provider_id)
        .is_some_and(Value::is_object)
    {
        return Ok(());
    }
    let base = crate::runtime::sidecar_url(env.runtime())
        .ok_or("start OpenCode before editing a builtin provider model")?;
    let body = reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .map_err(|_| "could not inspect native providers")?
        .get(format!("{base}/api/provider"))
        .basic_auth("opencode", Some(crate::runtime::server_password()))
        .send()
        .and_then(|response| response.error_for_status())
        .and_then(|response| response.text())
        .map_err(|_| "could not inspect native providers")?;
    let body: Value =
        serde_json::from_str(&body).map_err(|_| "native provider response is invalid")?;
    if body["data"].as_array().is_some_and(|providers| {
        providers
            .iter()
            .any(|provider| provider["id"] == provider_id)
    }) {
        Ok(())
    } else {
        Err("provider is not configured or loaded by OpenCode; add an endpoint first".into())
    }
}

/// Import a validated provider/model batch under the same writer lock as Settings.
/// The caller holds workflow configuration admission; no native session is rebound.
pub(crate) fn import_settings<T>(
    env: &Env,
    build: impl FnOnce(&Value) -> Result<(Value, T), String>,
) -> Result<(T, bool), String> {
    let _lock = lock(env)?;
    let current = crate::agent_config::read(env)?;
    let (next, result) = build(&current)?;
    let mut policy = read_policy(env)?;
    if next == current {
        // An OAuth-only import still changes runtime authentication.
        ensure_runtime_idle(env)?;
        return Ok((result, false));
    }
    if !next.is_object()
        || next["schemaVersion"].as_u64() != Some(crate::agent_config::SCHEMA_VERSION)
    {
        return Err("Imported model configuration has an unsupported schema".into());
    }
    ensure_runtime_idle(env)?;
    let _new_secrets = crate::agent_config::replace_settings(env, next)?;
    let saved = crate::agent_config::read(env)?;
    policy.configuration_revision = Some(revision(&saved, &policy));
    policy.apply_state = saved_state();
    write_policy(env, &policy)?;
    let restarted = match crate::runtime::restart_sidecar_if_running(env).and_then(|url| {
        if let Some(url) = url {
            wait_ready(&url)?;
            Ok(true)
        } else {
            Ok(false)
        }
    }) {
        Ok(restarted) => restarted,
        Err(error) => {
            policy.apply_state = "failed".into();
            write_policy(env, &policy)?;
            return Err(error);
        }
    };
    if restarted {
        policy.apply_state = "applied".into();
        write_policy(env, &policy)?;
    }
    let retained = credential_references(&saved);
    for obsolete in credential_references(&current).difference(&retained) {
        crate::secrets::delete(env, obsolete).map_err(|_| {
            "Imported settings were saved, but an obsolete OS credential could not be removed"
        })?;
    }
    Ok((result, restarted))
}

fn validate_native_variant(env: &Env, model: &str, variant: &str) -> Result<(), String> {
    model_key(model)?;
    identity(variant, "model variant")?;
    let (provider, id) = model.split_once('/').ok_or("invalid selected model")?;
    let base = crate::runtime::sidecar_url(env.runtime())
        .ok_or("start OpenCode before choosing a model reasoning effort")?;
    let body = reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .map_err(|_| "could not inspect model reasoning options")?
        .get(format!("{base}/api/model"))
        .basic_auth("opencode", Some(crate::runtime::server_password()))
        .send()
        .and_then(|r| r.error_for_status())
        .and_then(|r| r.text())
        .map_err(|_| "could not inspect deployed model reasoning options")?;
    let body: Value =
        serde_json::from_str(&body).map_err(|_| "deployed model catalog is invalid")?;
    let selected = body
        .get("data")
        .and_then(Value::as_array)
        .ok_or("deployed model catalog is unavailable")?
        .iter()
        .find(|entry| {
            entry["providerID"].as_str() == Some(provider)
                && entry["id"].as_str() == Some(id)
                && entry["enabled"].as_bool() != Some(false)
        })
        .ok_or("selected model is unavailable in the deployed catalog")?;
    if !selected
        .get("variants")
        .and_then(Value::as_array)
        .is_some_and(|variants| {
            variants
                .iter()
                .any(|entry| entry["id"].as_str() == Some(variant))
        })
    {
        return Err("the selected model does not advertise that reasoning effort".into());
    }
    Ok(())
}

pub fn discover(
    env: &Env,
    request: DiscoverModelSettings,
) -> Result<DiscoveredModelSettings, String> {
    let base = endpoint(&request.base_url)?;
    if !["openai", "anthropic"].contains(&request.kind.as_str()) {
        return Err("unsupported discovery protocol".into());
    }
    let key = match request.api_key {
        Some(key) => {
            if !key.is_empty() {
                text(&key, "API key", 16_384)?;
                Some(key)
            } else {
                None
            }
        }
        None => {
            let config = crate::agent_config::read(env)?;
            if let Some(id) = &request.provider_id {
                identity(id, "provider id")?;
                let options = &config["provider"][id]["options"];
                if options
                    .get("baseURL")
                    .and_then(Value::as_str)
                    .and_then(|url| endpoint(url).ok())
                    .as_deref()
                    == Some(&base)
                {
                    options
                        .get("apiKey")
                        .and_then(Value::as_str)
                        .filter(|key| !key.is_empty())
                        .map(|key| resolve_key(env, key))
                        .transpose()?
                } else {
                    None
                }
            } else {
                None
            }
        }
    };
    let found = crate::model_probe::probe_endpoint_models(&base, key.as_deref(), &request.kind)?;
    Ok(DiscoveredModelSettings {
        base_url: found.base_url,
        models: found
            .models
            .into_iter()
            .map(|m| DiscoveredModel {
                id: m.id,
                context: m.context,
            })
            .collect(),
    })
}

fn resolve_key(env: &Env, value: &str) -> Result<String, String> {
    if let Some(name) = value
        .strip_prefix("{env:")
        .and_then(|s| s.strip_suffix('}'))
    {
        if name.starts_with("OSD_SECRET_") {
            crate::secrets::read(env, name)
                .map_err(|_| "credential store is unavailable")?
                .ok_or_else(|| "provider credential is missing".into())
        } else {
            std::env::var(name)
                .map_err(|_| "provider credential environment variable is missing".into())
        }
    } else if value.contains("{file:") {
        Err("file-based credential discovery is unavailable; replace the key in Settings".into())
    } else {
        Ok(value.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn model() -> ModelDefinition {
        ModelDefinition {
            id: "new".into(),
            name: "New model".into(),
            context: Some(16_384),
            output: Some(2048),
            reasoning: None,
            modalities: None,
            variants: None,
            ..Default::default()
        }
    }

    #[test]
    fn credential_cleanup_preserves_shared_references_and_ignores_external_environment() {
        let reference = format!("{{env:OSD_SECRET_{}}}", "a".repeat(64));
        let before = json!({"provider":{"lab":{"options":{"apiKey":reference}}},"mcp":{"shared":{"environment":{"TOKEN":reference}}},"external":"{env:EXTERNAL_KEY}"});
        let mut shared = before.clone();
        shared["provider"]["lab"]["options"]
            .as_object_mut()
            .unwrap()
            .remove("apiKey");
        let retained = credential_references(&shared);
        assert!(credential_references(&before)
            .difference(&retained)
            .next()
            .is_none());
        shared["mcp"] = json!({});
        let retained = credential_references(&shared);
        assert_eq!(
            credential_references(&before)
                .difference(&retained)
                .cloned()
                .collect::<Vec<_>>(),
            vec![format!("OSD_SECRET_{}", "a".repeat(64))]
        );
    }
    fn config() -> Value {
        json!({"schemaVersion":1,"provider":{"lab":{"npm":"@ai-sdk/openai-compatible","options":{"baseURL":"http://localhost:8000/v1","apiKey":"{env:OSD_SECRET_SYNTHETIC}"},"models":{"old":{"name":"Old"},"new":{"name":"Before","limit":{"context":9999,"output":100},"reasoning":true,"variants":{"high":{}},"cost":{"input":1,"output":2}}}}}})
    }
    #[test]
    fn model_edit_clears_fields_and_preserves_other_models_and_costs() {
        let mut config = config();
        let mut policy = Policy::default();
        apply_change(
            &mut config,
            &mut policy,
            &ModelSettingsChange::SaveModel {
                provider_id: "lab".into(),
                model: model(),
            },
        )
        .unwrap();
        assert_eq!(
            config["provider"]["lab"]["models"]["old"],
            json!({"name":"Old"})
        );
        let result = &config["provider"]["lab"]["models"]["new"];
        assert_eq!(result["name"], "New model");
        assert_eq!(result["limit"], json!({"context":16384,"output":2048}));
        assert!(result.get("reasoning").is_none());
        assert!(result.get("variants").is_none());
        assert_eq!(result["cost"], json!({"input":1,"output":2}));
        // Partial limit must not be written so OpenCode 2.2.5 never drops the provider.
        apply_change(
            &mut config,
            &mut policy,
            &ModelSettingsChange::SaveModel {
                provider_id: "lab".into(),
                model: ModelDefinition {
                    context: None,
                    output: Some(2048),
                    ..model()
                },
            },
        )
        .unwrap();
        assert!(config["provider"]["lab"]["models"]["new"].get("limit").is_none());
    }
    #[test]
    fn nested_delete_rejects_references_then_removes_only_the_model() {
        let mut config = config();
        config["model"] = json!("lab/old");
        let mut policy = Policy::default();
        assert!(apply_change(
            &mut config,
            &mut policy,
            &ModelSettingsChange::DeleteModel {
                provider_id: "lab".into(),
                model_id: "old".into()
            }
        )
        .unwrap_err()
        .contains("default"));
        config.as_object_mut().unwrap().remove("model");
        apply_change(
            &mut config,
            &mut policy,
            &ModelSettingsChange::DeleteModel {
                provider_id: "lab".into(),
                model_id: "old".into(),
            },
        )
        .unwrap();
        assert!(config["provider"]["lab"]["models"].get("old").is_none());
        assert!(config["provider"]["lab"]["models"].get("new").is_some());
    }
    #[test]
    fn credential_keep_clear_and_replace_are_explicit() {
        let mut config = config();
        let mut policy = Policy::default();
        let input = || ProviderDefinition {
            id: "lab".into(),
            name: "Lab".into(),
            npm: "@ai-sdk/openai-compatible".into(),
            base_url: "http://localhost:8000/v1".into(),
            ..Default::default()
        };
        apply_change(
            &mut config,
            &mut policy,
            &ModelSettingsChange::SaveProvider {
                provider: input(),
                credential: CredentialChange::Keep,
            },
        )
        .unwrap();
        assert_eq!(
            config["provider"]["lab"]["options"]["apiKey"],
            "{env:OSD_SECRET_SYNTHETIC}"
        );
        apply_change(
            &mut config,
            &mut policy,
            &ModelSettingsChange::SaveProvider {
                provider: input(),
                credential: CredentialChange::Clear,
            },
        )
        .unwrap();
        assert!(config["provider"]["lab"]["options"].get("apiKey").is_none());
        assert!(apply_change(
            &mut config,
            &mut policy,
            &ModelSettingsChange::SaveProvider {
                provider: input(),
                credential: CredentialChange::Replace {
                    value: "__redacted__".into()
                }
            }
        )
        .is_err());
    }
    #[test]
    fn snapshots_never_return_credentials() {
        let mut config = config();
        config["provider"]["lab"]["options"]["apiKey"] = json!("synthetic-private-key");
        config["provider"]["lab"]["models"]["new"]["variants"] =
            json!({"high":{"token":"synthetic-private-value","reasoningEffort":"high"}});
        let text = serde_json::to_string(&snapshot(&config, &Policy::default())).unwrap();
        assert!(!text.contains("synthetic-private"));
        assert!(text.contains("hasCredential\":true"));
        assert!(text.contains("reasoningEffort"));
    }
    #[test]
    fn disabling_is_host_policy_and_does_not_rebind_defaults() {
        let mut config = config();
        config["model"] = json!("lab/new");
        let mut policy = Policy::default();
        apply_change(
            &mut config,
            &mut policy,
            &ModelSettingsChange::SetDisabled {
                model: "lab/new".into(),
                disabled: true,
            },
        )
        .unwrap();
        assert_eq!(config["model"], "lab/new");
        assert!(config.get("disabled_models").is_none());
        assert!(apply_change(
            &mut config,
            &mut policy,
            &ModelSettingsChange::SetAgent {
                agent_id: "build".into(),
                model: Some("lab/new".into())
            }
        )
        .is_err());
        assert_eq!(snapshot(&config, &policy).references[0].model, "lab/new");
    }
    #[test]
    fn builtin_model_override_preserves_native_adapter_and_credentials() {
        let mut config = json!({"schemaVersion":1,"provider":{"vertex":{"options":{"project":"research","apiKey":"{env:VERTEX_KEY}"}}}});
        let mut policy = Policy::default();
        apply_change(
            &mut config,
            &mut policy,
            &ModelSettingsChange::SaveModel {
                provider_id: "vertex".into(),
                model: model(),
            },
        )
        .unwrap();
        assert_eq!(
            config["provider"]["vertex"]["options"],
            json!({"project":"research","apiKey":"{env:VERTEX_KEY}"})
        );
        assert!(config["provider"]["vertex"].get("npm").is_none());
        assert_eq!(
            config["provider"]["vertex"]["models"]["new"]["name"],
            "New model"
        );
        assert_eq!(snapshot(&config, &policy).providers[0].kind, "builtin");
    }
    #[test]
    fn provider_removal_is_reversible_policy_without_changing_native_config() {
        let mut config = config();
        config["model"] = json!("lab/new");
        let before = config.clone();
        let mut policy = Policy::default();
        let before_revision = revision(&config, &policy);
        apply_change(
            &mut config,
            &mut policy,
            &ModelSettingsChange::SetProviderDisabled {
                provider_id: "lab".into(),
                disabled: true,
            },
        )
        .unwrap();
        assert_eq!(config, before);
        assert!(policy_disables(&policy, "lab/any-other-model"));
        assert_ne!(revision(&config, &policy), before_revision);
        assert_eq!(snapshot(&config, &policy).disabled_providers, vec!["lab"]);
        assert!(apply_change(
            &mut config,
            &mut policy,
            &ModelSettingsChange::SetDefault {
                model: "lab/old".into()
            }
        )
        .is_err());
        apply_change(
            &mut config,
            &mut policy,
            &ModelSettingsChange::SetProviderDisabled {
                provider_id: "lab".into(),
                disabled: false,
            },
        )
        .unwrap();
        assert!(!policy_disables(&policy, "lab/any-other-model"));
        assert_eq!(config, before);
    }
    #[test]
    fn builtin_credential_edit_keeps_adapter_options_and_model_overrides() {
        let mut config = json!({"schemaVersion":1,"provider":{"vertex":{"options":{"project":"research"},"models":{"gemini":{"name":"Gemini"}}}}});
        let mut policy = Policy::default();
        apply_change(
            &mut config,
            &mut policy,
            &ModelSettingsChange::SetProviderCredential {
                provider_id: "vertex".into(),
                credential: CredentialChange::Replace {
                    value: "synthetic-key".into(),
                },
            },
        )
        .unwrap();
        assert_eq!(
            config["provider"]["vertex"]["options"]["project"],
            "research"
        );
        assert_eq!(
            config["provider"]["vertex"]["models"]["gemini"]["name"],
            "Gemini"
        );
        assert!(config["provider"]["vertex"].get("npm").is_none());
        apply_change(
            &mut config,
            &mut policy,
            &ModelSettingsChange::SetProviderCredential {
                provider_id: "vertex".into(),
                credential: CredentialChange::Clear,
            },
        )
        .unwrap();
        assert!(config["provider"]["vertex"]["options"]
            .get("apiKey")
            .is_none());
    }
    #[test]
    fn endpoints_and_metadata_reject_secret_or_invalid_values() {
        for url in [
            "file:///secret",
            "https://user:key@example.test/v1",
            "https://example.test/v1?token=private",
        ] {
            assert!(endpoint(url).is_err());
        }
        let mut model = model();
        model.context = Some(100);
        assert!(validate_definition(&model).is_err());
        model.context = None;
        model.variants = Some(BTreeMap::from([(
            "high".into(),
            json!({"apiKey":"private"}),
        )]));
        assert!(validate_definition(&model).is_err());
    }
    #[test]
    fn model_change_clears_effort_but_repeated_binding_preserves_it() {
        let mut config = config();
        config["agent"] = json!({"research":{"model":"lab/old","variant":"high"}});
        let mut policy = Policy::default();
        apply_change(
            &mut config,
            &mut policy,
            &ModelSettingsChange::SetAgent {
                agent_id: "research".into(),
                model: Some("lab/old".into()),
            },
        )
        .unwrap();
        assert_eq!(config["agent"]["research"]["variant"], "high");
        apply_change(
            &mut config,
            &mut policy,
            &ModelSettingsChange::SetAgent {
                agent_id: "research".into(),
                model: Some("lab/new".into()),
            },
        )
        .unwrap();
        assert!(config["agent"]["research"].get("variant").is_none());
    }
    #[test]
    fn snapshot_redacts_legacy_url_credentials_but_keeps_reasoning_token_budget() {
        let mut config = config();
        config["provider"]["lab"]["options"]["baseURL"] =
            json!("https://user:synthetic-key@example.test/v1");
        config["provider"]["lab"]["models"]["new"]["variants"] =
            json!({"high":{"budgetTokens":2000}});
        let state = snapshot(&config, &Policy::default());
        assert!(state.providers[0].definition.base_url.is_empty());
        assert_eq!(
            state.providers[0]
                .models
                .iter()
                .find(|model| model.definition.id == "new")
                .unwrap()
                .definition
                .variants
                .as_ref()
                .unwrap()["high"]["budgetTokens"],
            2000
        );
        assert!(!serde_json::to_string(&state)
            .unwrap()
            .contains("synthetic-key"));
    }
    #[test]
    fn selected_fingerprint_ignores_unrelated_models_and_tracks_selected_edits() {
        let mut config = config();
        let catalog = json!({});
        let first = selected_fingerprint(&config, &catalog, "lab", "new", false);
        config["model"] = json!("other/model");
        config["provider"]["other"] = json!({"options":{"baseURL":"https://example.test/v1"}});
        config["provider"]["lab"]["models"]["old"]["name"] = json!("Renamed unrelated model");
        assert_eq!(
            selected_fingerprint(&config, &catalog, "lab", "new", false),
            first
        );
        config["provider"]["lab"]["models"]["new"]["limit"]["context"] = json!(12000);
        assert_ne!(
            selected_fingerprint(&config, &catalog, "lab", "new", false),
            first
        );
        assert_ne!(
            selected_fingerprint(&config, &catalog, "lab", "new", true),
            selected_fingerprint(&config, &catalog, "lab", "new", false)
        );
    }
    #[test]
    fn explicit_tests_survive_reload_and_selected_configuration_changes_make_them_stale() {
        let root = std::env::temp_dir().join(format!(
            "matscope-model-test-observations-{}",
            crate::runtime::random_hex(12)
        ));
        let env = Env::new(
            root.clone(),
            root.join("resources"),
            Some(root.join("documents")),
            "test".into(),
        );
        let first = list(&env).unwrap();
        std::fs::write(crate::agent_config::config_file(&env), config().to_string()).unwrap();
        let before = list(&env).unwrap();
        assert!(before.model_tests.is_empty());
        record_model_test(
            &env,
            "lab/new",
            "connectivity",
            true,
            1_700_000_000_000,
            None,
        )
        .unwrap();
        record_model_test(
            &env,
            "lab/new",
            "tools",
            false,
            1_700_000_000_001,
            Some("synthetic-private-key tool failure request text"),
        )
        .unwrap();
        let saved = list(&env).unwrap();
        assert_eq!(
            saved.revision, before.revision,
            "Test observations cannot invalidate config optimistic revisions"
        );
        assert_eq!(saved.model_tests.len(), 2);
        assert_eq!(saved.model_tests[0].status, "passed");
        assert_eq!(saved.model_tests[1].test_type, ModelTestType::Tools);
        assert_eq!(saved.model_tests[1].status, "failed");
        assert_eq!(
            saved.model_tests[1].error.as_deref(),
            Some("Model tool compatibility test failed")
        );
        let disk = std::fs::read_to_string(policy_path(&env)).unwrap();
        assert!(!disk.contains("synthetic-private-key") && !disk.contains("request text"));
        let changed_unrelated = save(
            &env,
            SaveModelSettings {
                expected_revision: saved.revision,
                change: ModelSettingsChange::SaveModel {
                    provider_id: "lab".into(),
                    model: ModelDefinition {
                        id: "old".into(),
                        name: "Unrelated edit".into(),
                        ..model()
                    },
                },
            },
        )
        .unwrap();
        assert_eq!(changed_unrelated.model_tests[0].status, "passed");
        let changed_selected = save(
            &env,
            SaveModelSettings {
                expected_revision: changed_unrelated.revision,
                change: ModelSettingsChange::SaveModel {
                    provider_id: "lab".into(),
                    model: ModelDefinition {
                        name: "Selected edit".into(),
                        ..model()
                    },
                },
            },
        )
        .unwrap();
        assert!(changed_selected
            .model_tests
            .iter()
            .all(|observation| observation.status == "stale"));
        assert!(list(&env)
            .unwrap()
            .model_tests
            .iter()
            .all(|observation| observation.status == "stale"));
        record_model_test(
            &env,
            "lab/new",
            "connectivity",
            true,
            1_700_000_000_002,
            None,
        )
        .unwrap();
        let rechecked = list(&env).unwrap();
        assert_eq!(rechecked.model_tests[0].status, "passed");
        assert_eq!(
            rechecked.model_tests[1].status, "stale",
            "Connectivity cannot claim tool compatibility"
        );
        assert!(record_model_test(&env, "lab/new", "all", true, 1, None).is_err());
        assert!(!first.revision.is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn old_policy_without_test_observations_remains_readable() {
        let policy: Policy =
            serde_json::from_value(json!({"schemaVersion":1,"disabledModels":[]})).unwrap();
        assert!(snapshot(&config(), &policy).model_tests.is_empty());
    }
    #[test]
    fn workspace_and_draft_references_block_deletion_without_loading_a_worker() {
        let root = std::env::temp_dir().join(format!(
            "matscope-model-references-{}",
            crate::runtime::random_hex(12)
        ));
        let env = Env::new(
            root.clone(),
            root.join("resources"),
            Some(root.join("documents")),
            "test".into(),
        );
        list(&env).unwrap();
        std::fs::write(crate::agent_config::config_file(&env), config().to_string()).unwrap();
        let workspace = crate::runtime::workspace_dir(&env).unwrap();
        std::fs::create_dir_all(workspace.join(".agents/agents")).unwrap();
        std::fs::write(
            workspace.join(".agents/agent.json"),
            json!({"schemaVersion":1,"model":"lab/new"}).to_string(),
        )
        .unwrap();
        std::fs::write(
            workspace.join(".agents/agents/worker.md"),
            "---\nmodel: lab/old\n---\nResearch worker",
        )
        .unwrap();
        let state = list(&env).unwrap();
        assert!(state
            .references
            .iter()
            .any(|reference| reference.kind == "workspace" && reference.model == "lab/new"));
        assert!(state
            .references
            .iter()
            .any(|reference| reference.kind == "workspace" && reference.model == "lab/old"));
        assert!(save(
            &env,
            SaveModelSettings {
                expected_revision: state.revision.clone(),
                change: ModelSettingsChange::DeleteModel {
                    provider_id: "lab".into(),
                    model_id: "new".into()
                }
            }
        )
        .err()
        .unwrap()
        .contains("workspace"));
        std::fs::remove_file(workspace.join(".agents/agent.json")).unwrap();
        std::fs::create_dir_all(workspace.join(".openscience")).unwrap();
        let database = workspace.join(".openscience/workflows.db");
        let connection = rusqlite::Connection::open(&database).unwrap();
        connection.execute_batch("CREATE TABLE workflow_meta(key TEXT PRIMARY KEY,value INTEGER); INSERT INTO workflow_meta VALUES('schema_version',1); CREATE TABLE workflow_drafts(id TEXT,json TEXT); CREATE TABLE workflow_runs(id TEXT,json TEXT);").unwrap();
        let node = json!({"kind":"agent","id":"research","expertId":"materials-data","goal":"Examine","model":{"kind":"pinned","modelId":"lab/new","variant":null}});
        let draft = json!({"id":"draft-1","revision":1,"definition":{"schemaVersion":1,"title":"Pinned research","goal":"Examine evidence","nodes":[node.clone()]},"updatedAt":1});
        connection
            .execute(
                "INSERT INTO workflow_drafts VALUES('draft-1',?1)",
                [draft.to_string()],
            )
            .unwrap();
        let state = list(&env).unwrap();
        assert!(state
            .references
            .iter()
            .any(|reference| reference.kind == "workflow" && reference.model == "lab/new"));
        assert!(save(
            &env,
            SaveModelSettings {
                expected_revision: state.revision.clone(),
                change: ModelSettingsChange::DeleteModel {
                    provider_id: "lab".into(),
                    model_id: "new".into()
                }
            }
        )
        .err()
        .unwrap()
        .contains("draft-1"));
        connection
            .execute("DELETE FROM workflow_drafts", [])
            .unwrap();
        let mut run = json!({"schemaVersion":1,"engine":"matscope-local","runId":"run-1","revisionId":"revision-1","title":"Research","goal":"Examine","status":"paused","control":"paused","limits":{"maxParallelNodes":2,"maxNodes":12,"maxAttempts":2,"maxAssignments":24},"assignmentsStarted":0,"nodes":[{"node":node,"status":"queued","binding":{"expertId":"materials-data","modelId":"lab/new","variant":null,"configurationFingerprint":"x","profileRevision":"x","runtimeVersion":"2.2.5"},"attempts":[]}],"sequence":1,"createdAt":1,"updatedAt":1});
        connection
            .execute(
                "INSERT INTO workflow_runs VALUES('run-1',?1)",
                [run.to_string()],
            )
            .unwrap();
        assert!(save(
            &env,
            SaveModelSettings {
                expected_revision: state.revision.clone(),
                change: ModelSettingsChange::DeleteModel {
                    provider_id: "lab".into(),
                    model_id: "new".into()
                }
            }
        )
        .err()
        .unwrap()
        .contains("run-1"));
        run["status"] = json!("complete");
        connection
            .execute("UPDATE workflow_runs SET json=?1", [run.to_string()])
            .unwrap();
        let deleted = save(
            &env,
            SaveModelSettings {
                expected_revision: state.revision,
                change: ModelSettingsChange::DeleteModel {
                    provider_id: "lab".into(),
                    model_id: "new".into(),
                },
            },
        )
        .unwrap();
        assert!(deleted.providers[0]
            .models
            .iter()
            .all(|model| model.definition.id != "new"));
        assert!(deleted
            .references
            .iter()
            .all(|reference| reference.model != "lab/new"));
        drop(connection);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn activity_guard_checks_later_pages_without_an_age_cutoff() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let server = std::thread::spawn(move || {
            for page in 0..2 {
                let deadline = Instant::now() + Duration::from_secs(3);
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(error)
                            if error.kind() == std::io::ErrorKind::WouldBlock
                                && Instant::now() < deadline =>
                        {
                            std::thread::sleep(Duration::from_millis(5))
                        }
                        _ => panic!("missing session inventory request"),
                    }
                };
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut bytes = [0_u8; 8192];
                let count = stream.read(&mut bytes).unwrap();
                let request = String::from_utf8_lossy(&bytes[..count]);
                if page == 1 {
                    assert!(request
                        .lines()
                        .next()
                        .unwrap_or("")
                        .contains("cursor=page-2"));
                }
                let body = if page == 0 { json!({"data":[{"time":{"busy":1,"idle":2}}],"cursor":{"next":"page-2"}}) }
                else { json!({"data":[{"time":{"updated":0,"busy":1,"idle":0}}],"cursor":{"next":null}}) }.to_string();
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
            }
        });
        assert!(inspect_active_sessions(&format!("http://{address}"))
            .unwrap_err()
            .contains("running OpenCode turns"));
        server.join().unwrap();
    }
    #[test]
    fn activity_guard_accepts_terminal_empty_or_repeated_pages_with_next_cursors() {
        use std::io::{Read, Write};
        for repeated in [false, true] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let server = std::thread::spawn(move || {
                for page in 0..2 {
                    let (mut stream, _) = listener.accept().unwrap();
                    stream
                        .set_read_timeout(Some(Duration::from_secs(2)))
                        .unwrap();
                    let mut bytes = [0_u8; 8192];
                    stream.read(&mut bytes).unwrap();
                    let sessions = if page == 0 || repeated {
                        json!([{"id":"session-1","time":{"busy":1,"idle":2}}])
                    } else {
                        json!([])
                    };
                    let body = json!({"data":sessions,"cursor":{"next":format!("cursor-{page}")}})
                        .to_string();
                    write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
                }
            });
            assert!(inspect_active_sessions(&format!("http://{address}")).is_ok());
            server.join().unwrap();
        }
    }
    #[test]
    fn revision_conflicts_leave_files_unchanged_and_policy_survives_reload() {
        let root = std::env::temp_dir().join(format!(
            "matscope-model-settings-{}",
            crate::runtime::random_hex(12)
        ));
        let env = Env::new(
            root.clone(),
            root.join("resources"),
            Some(root.join("documents")),
            "test".into(),
        );
        let first = list(&env).unwrap();
        let updated = save(
            &env,
            SaveModelSettings {
                expected_revision: first.revision.clone(),
                change: ModelSettingsChange::SetDisabled {
                    model: "openai/example".into(),
                    disabled: true,
                },
            },
        )
        .unwrap();
        assert_eq!(updated.disabled_models, vec!["openai/example"]);
        assert_eq!(updated.apply_state, "applied");
        assert!(save(
            &env,
            SaveModelSettings {
                expected_revision: first.revision,
                change: ModelSettingsChange::SetDefault {
                    model: "lab/old".into()
                }
            }
        )
        .is_err());
        assert_eq!(list(&env).unwrap().revision, updated.revision);
        assert!(ensure_model_allowed(&env, "openai/example").is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn new_provider_requires_ascii_id_and_batch_save_models_writes_entries() {
        let mut config = json!({"schemaVersion": 1, "provider": {}});
        let mut policy = Policy::default();
        assert!(apply_change(
            &mut config,
            &mut policy,
            &ModelSettingsChange::SaveProvider {
                provider: ProviderDefinition {
                    id: "波尔".into(),
                    name: "波尔".into(),
                    npm: "@ai-sdk/openai-compatible".into(),
                    base_url: "http://127.0.0.1:3425/v1".into(),
                    ..Default::default()
                },
                credential: CredentialChange::Keep,
            },
        )
        .is_err());

        apply_change(
            &mut config,
            &mut policy,
            &ModelSettingsChange::SaveProvider {
                provider: ProviderDefinition {
                    id: "magpie".into(),
                    name: "波尔网关".into(),
                    npm: "@ai-sdk/openai-compatible".into(),
                    base_url: "http://127.0.0.1:3425/v1".into(),
                    headers: Some(BTreeMap::from([("X-Title".into(), "MatScope".into())])),
                    timeout: Some(30_000),
                    set_cache_key: Some(true),
                    env: Some(vec!["MAGPIE_KEY".into()]),
                    ..Default::default()
                },
                credential: CredentialChange::Replace {
                    value: "magpie".into(),
                },
            },
        )
        .unwrap();

        apply_change(
            &mut config,
            &mut policy,
            &ModelSettingsChange::SaveModels {
                provider_id: "magpie".into(),
                models: vec![
                    ModelDefinition {
                        id: "open-bohrium/qwen3.8-max".into(),
                        name: "Qwen 3.8 Max".into(),
                        context: Some(128_000),
                        output: Some(16_384),
                        toolcall: Some(true),
                        ..Default::default()
                    },
                    ModelDefinition {
                        id: "open-bohrium/deepseek-v4".into(),
                        name: "DeepSeek V4".into(),
                        context: Some(64_000),
                        output: None,
                        reasoning: Some(true),
                        ..Default::default()
                    },
                ],
            },
        )
        .unwrap();

        assert_eq!(
            config["provider"]["magpie"]["models"]["open-bohrium/qwen3.8-max"]["limit"],
            json!({"context": 128_000, "output": 16_384})
        );
        assert_eq!(
            config["provider"]["magpie"]["models"]["open-bohrium/qwen3.8-max"]["toolcall"],
            true
        );
        assert!(
            config["provider"]["magpie"]["models"]["open-bohrium/deepseek-v4"].get("limit").is_none()
        );
        assert_eq!(
            config["provider"]["magpie"]["models"]["open-bohrium/deepseek-v4"]["reasoning"],
            true
        );
        assert_eq!(config["provider"]["magpie"]["options"]["timeout"], 30_000);
        assert_eq!(config["provider"]["magpie"]["options"]["setCacheKey"], true);
        assert_eq!(config["provider"]["magpie"]["env"], json!(["MAGPIE_KEY"]));
    }

    #[test]
    fn save_native_provider_json_supports_full_opencode_schema_and_protects_keys() {
        let mut config = json!({"schemaVersion": 1, "provider": {}});
        let mut policy = Policy::default();
        apply_change(
            &mut config,
            &mut policy,
            &ModelSettingsChange::SaveNativeProviderJson {
                provider_id: "openrouter".into(),
                config: json!({
                    "name": "OpenRouter",
                    "npm": "@openrouter/ai-sdk-provider",
                    "env": ["OPENROUTER_API_KEY"],
                    "options": {
                        "baseURL": "https://openrouter.ai/api/v1",
                        "headers": {
                            "HTTP-Referer": "https://matscope.local",
                            "Authorization": "should-never-expose-in-snapshot"
                        },
                        "timeout": 45000,
                        "setCacheKey": true,
                        "apiKey": "sk-secret-raw"
                    },
                    "models": {
                        "deepseek/deepseek-r1": {
                            "name": "DeepSeek R1",
                            "reasoning": true,
                            "toolcall": true,
                            "limit": { "context": 128000, "output": 16384 },
                            "cost": { "input": 0.55, "output": 2.19 }
                        }
                    }
                }),
                credential: CredentialChange::Keep,
            },
        )
        .unwrap();

        let snap = snapshot(&config, &policy);
        let p = snap.providers.iter().find(|p| p.definition.id == "openrouter").unwrap();
        assert_eq!(p.kind, "custom");
        assert!(p.has_credential);
        assert_eq!(p.definition.timeout, Some(45_000));
        assert_eq!(p.definition.set_cache_key, Some(true));
        assert_eq!(p.definition.env.as_deref(), Some(&["OPENROUTER_API_KEY".into()][..]));
        // Authorization header must be redacted in snapshots while benign headers remain.
        let hdrs = p.definition.headers.as_ref().unwrap();
        assert_eq!(hdrs.get("HTTP-Referer").map(String::as_str), Some("https://matscope.local"));
        assert!(!hdrs.contains_key("Authorization"));
        assert_eq!(p.models[0].definition.toolcall, Some(true));
        assert_eq!(p.models[0].definition.cost.as_ref().and_then(|c| c.input), Some(0.55));
    }

    #[test]
    fn overlay_tombstone_lifecycle_sync_override_delete_restore_and_disable() {
        let mut config = json!({"schemaVersion": 1, "provider": {}});
        let mut policy = Policy::default();
        let mut baseline = crate::opencode_import::SharedBaseline {
            providers: BTreeMap::from([(
                "magpie".into(),
                json!({
                    "name": "Magpie Gateway",
                    "npm": "@ai-sdk/openai-compatible",
                    "options": { "baseURL": "http://127.0.0.1:3425/v1", "apiKey": "magpie" },
                    "models": {
                        "open-bohrium/qwen3.8-max": { "name": "Qwen 3.8 Max", "limit": { "context": 128_000 } },
                        "open-bohrium/glm-4": { "name": "GLM 4" }
                    }
                }),
            )]),
            keys: BTreeMap::new(),
            default_model: Some("magpie/open-bohrium/qwen3.8-max".into()),
        };

        apply_change_with_baseline(
            &mut config,
            &mut policy,
            &ModelSettingsChange::SetShareLocalConfig { enabled: true },
            Some(&baseline),
            &|_| None,
        )
        .unwrap();

        let snap = snapshot(&config, &policy);
        assert!(snap.share_local_config);
        let magpie = snap.providers.iter().find(|p| p.definition.id == "magpie").unwrap();
        assert_eq!(magpie.source, Some("shared"));
        assert_eq!(magpie.models.len(), 2);
        assert_eq!(snap.default_model.as_deref(), Some("magpie/open-bohrium/qwen3.8-max"));

        // Edit shared provider -> overridden; subsequent sync must keep overridden endpoint URL.
        apply_change(
            &mut config,
            &mut policy,
            &ModelSettingsChange::SaveProvider {
                provider: ProviderDefinition {
                    id: "magpie".into(),
                    name: "My Magpie".into(),
                    npm: "@ai-sdk/openai-compatible".into(),
                    base_url: "http://127.0.0.1:4000/v1".into(),
                    ..Default::default()
                },
                credential: CredentialChange::Keep,
            },
        )
        .unwrap();
        assert_eq!(provider_source(&policy, "magpie"), "overridden");

        // Delete one shared model -> tombstone prevents re-adding on sync.
        apply_change(
            &mut config,
            &mut policy,
            &ModelSettingsChange::DeleteModel {
                provider_id: "magpie".into(),
                model_id: "open-bohrium/glm-4".into(),
            },
        )
        .unwrap();
        assert!(policy.hidden_shared_models.contains("magpie/open-bohrium/glm-4"));

        // Baseline updates on disk: add model-3 while still offering glm-4 & old URL.
        baseline.providers.get_mut("magpie").unwrap()["models"]["open-bohrium/deepseek-v4"] =
            json!({ "name": "DeepSeek V4" });
        apply_change_with_baseline(
            &mut config,
            &mut policy,
            &ModelSettingsChange::SyncShared,
            Some(&baseline),
            &|_| None,
        )
        .unwrap();
        assert_eq!(config["provider"]["magpie"]["options"]["baseURL"], "http://127.0.0.1:4000/v1");
        assert!(config["provider"]["magpie"]["models"].get("open-bohrium/glm-4").is_none());
        assert!(config["provider"]["magpie"]["models"].get("open-bohrium/deepseek-v4").is_some());

        // Restore tombstoned model -> returns from baseline.
        apply_change_with_baseline(
            &mut config,
            &mut policy,
            &ModelSettingsChange::RestoreSharedModel {
                provider_id: "magpie".into(),
                model_id: "open-bohrium/glm-4".into(),
            },
            Some(&baseline),
            &|_| None,
        )
        .unwrap();
        assert!(config["provider"]["magpie"]["models"].get("open-bohrium/glm-4").is_some());

        // Turn sharing off -> overridden provider remains, purely shared models removed.
        apply_change_with_baseline(
            &mut config,
            &mut policy,
            &ModelSettingsChange::SetShareLocalConfig { enabled: false },
            None,
            &|_| None,
        )
        .unwrap();
        assert!(!policy.share_local_config);
        assert!(policy.share_local_config_explicit);
        assert!(config["provider"].get("magpie").is_some());
        assert!(config["provider"]["magpie"]["models"].get("open-bohrium/deepseek-v4").is_none());
    }

    #[test]
    fn shared_local_sync_defaults_to_enabled_and_tracks_default_model_updates() {
        let dir = std::env::temp_dir().join(format!(
            "matscope-sync-default-{}",
            crate::runtime::random_hex(6)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let env = Env::new(dir.clone(), dir.join("res"), None, "test".into());
        // Legacy policy written with `shareLocalConfig: false` before user ever toggled it
        // upgrades automatically to true.
        std::fs::create_dir_all(crate::agent_config::profile_dir(&env)).unwrap();
        std::fs::write(
            policy_path(&env),
            r#"{"schemaVersion":1,"disabledModels":[],"shareLocalConfig":false}"#,
        )
        .unwrap();
        assert!(read_policy(&env).unwrap().share_local_config);

        // Explicit opt-out stays disabled.
        std::fs::write(
            policy_path(&env),
            r#"{"schemaVersion":1,"disabledModels":[],"shareLocalConfig":false,"shareLocalConfigExplicit":true}"#,
        )
        .unwrap();
        assert!(!read_policy(&env).unwrap().share_local_config);

        // Updating default_model in baseline propagates when tracked.
        let mut config = json!({"schemaVersion": 1, "provider": {}});
        let mut policy = Policy::default();
        assert!(policy.share_local_config);
        let baseline1 = crate::opencode_import::SharedBaseline {
            providers: BTreeMap::from([(
                "lab".into(),
                json!({"models": {"m1": {"name": "M1"}, "m2": {"name": "M2"}}}),
            )]),
            keys: BTreeMap::new(),
            default_model: Some("lab/m1".into()),
        };
        merge_shared_baseline(&mut config, &mut policy, &baseline1, &|_| None).unwrap();
        assert_eq!(config["model"], "lab/m1");

        let baseline2 = crate::opencode_import::SharedBaseline {
            default_model: Some("lab/m2".into()),
            ..baseline1
        };
        merge_shared_baseline(&mut config, &mut policy, &baseline2, &|_| None).unwrap();
        assert_eq!(config["model"], "lab/m2");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
