//! Explicitly saved workflow library. Temporary runs do not write this catalog.
use super::{evoflow::EvoFlowScheduler, store, validation, Definition};
use crate::Env;
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    Project,
    Builtin,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SavedWorkflow {
    pub id: String,
    pub scope: Scope,
    pub version: u64,
    pub definition: Definition,
    pub updated_at: u64,
    #[serde(default, skip_serializing)]
    sdk_app_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveInput {
    pub id: Option<String>,
    pub scope: Scope,
    pub definition: Definition,
    pub expected_version: Option<u64>,
}

#[derive(Serialize)]
pub struct Library {
    pub project: Vec<SavedWorkflow>,
    pub builtin: Vec<SavedWorkflow>,
}

fn directory(env: &Env, workspace: &Path, scope: Scope) -> Result<PathBuf, String> {
    match scope {
        Scope::Project => {
            store::state_directory(workspace).map(|directory| directory.join("workflow-library"))
        }
        Scope::Builtin => Ok(env.data_dir().join("workflows")),
    }
}

fn check_path(path: &Path) -> Result<(), String> {
    for component in path.ancestors() {
        crate::agent_config::reject_link(component)?;
    }
    Ok(())
}

fn lock(directory: &Path) -> Result<File, String> {
    check_path(directory)?;
    std::fs::create_dir_all(directory).map_err(|_| "Could not create workflow library")?;
    let path = directory.join("library.lock");
    check_path(&path)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(|_| "Could not open workflow library lock")?;
    crate::runtime::tighten_private(&path);
    file.lock().map_err(|_| "Could not lock workflow library")?;
    Ok(file)
}

fn read(directory: &Path) -> Result<Vec<SavedWorkflow>, String> {
    let path = directory.join("library.json");
    check_path(&path)?;
    let file = match File::open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(_) => return Err("Could not read workflow library".into()),
    };
    let mut bytes = Vec::new();
    file.take(4_194_305)
        .read_to_end(&mut bytes)
        .map_err(|_| "Could not read workflow library")?;
    if bytes.len() > 4_194_304 {
        return Err("Workflow library is too large".into());
    }
    serde_json::from_slice(&bytes).map_err(|_| "Saved workflow library is invalid".into())
}

fn persist(directory: &Path, workflows: &[SavedWorkflow]) -> Result<(), String> {
    // sdkAppId is private correlation metadata; API serializers omit it.
    let mut records =
        serde_json::to_value(workflows).map_err(|_| "Could not encode workflow library")?;
    if let Some(records) = records.as_array_mut() {
        for (record, workflow) in records.iter_mut().zip(workflows) {
            if let Some(record) = record.as_object_mut() {
                record.insert(
                    "sdkAppId".into(),
                    serde_json::to_value(&workflow.sdk_app_id)
                        .map_err(|_| "Could not encode SDK identity")?,
                );
            }
        }
    }
    let temporary = directory.join(format!("library-{}.tmp", store::id("save")?));
    let destination = directory.join("library.json");
    check_path(&temporary)?;
    check_path(&destination)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .map_err(|_| "Could not stage workflow library")?;
    let bytes = serde_json::to_vec(&records).map_err(|_| "Could not encode workflow library")?;
    file.write_all(&bytes)
        .and_then(|()| file.sync_all())
        .map_err(|_| "Could not persist workflow library")?;
    drop(file);
    std::fs::rename(&temporary, &destination).map_err(|_| "Could not replace workflow library")?;
    crate::runtime::tighten_private(&destination);
    Ok(())
}

pub fn list(env: &Env, workspace: &Path) -> Result<Library, String> {
    Ok(Library {
        project: read(&directory(env, workspace, Scope::Project)?)?,
        builtin: read(&directory(env, workspace, Scope::Builtin)?)?,
    })
}

pub fn save(env: &Env, workspace: &Path, input: SaveInput) -> Result<SavedWorkflow, String> {
    validation::definition(&input.definition)?;
    let directory = directory(env, workspace, input.scope)?;
    let _lock = lock(&directory)?;
    let mut workflows = read(&directory)?;
    let identity = match input.id {
        Some(id) => {
            validation::identity(&id)?;
            id
        }
        None => store::id("saved")?,
    };
    let existing = workflows.iter().find(|workflow| workflow.id == identity);
    match (existing, input.expected_version) {
        (Some(existing), Some(expected)) if existing.version == expected => {}
        (Some(_), _) => return Err("Saved workflow changed; reload it before saving".into()),
        (None, Some(1))
            if input.scope == Scope::Builtin
                && [
                    "literatureReview",
                    "dataAnalysis",
                    "hypothesisComparison",
                    "materialsResearch",
                ]
                .contains(&identity.as_str()) => {}
        (None, None) => {}
        _ => return Err("Saved workflow was removed or changed; reload the library".into()),
    }
    use sha2::{Digest, Sha256};
    let scope_key = match input.scope {
        Scope::Builtin => "builtin".into(),
        Scope::Project => format!(
            "project-{:x}",
            Sha256::digest(workspace.to_string_lossy().as_bytes())
        ),
    };
    let sdk_state = env.data_dir().join("workflows/sdk-library").join(scope_key);
    check_path(&sdk_state)?;
    std::fs::create_dir_all(&sdk_state).map_err(|_| "Could not create workflow SDK store")?;
    let app_id = if super::engine::default_engine(env) == super::EngineKind::EvoFlow {
        match EvoFlowScheduler::from_env(env) {
            Ok(driver) => Some(driver.save_definition(
                &input.definition,
                existing.and_then(|workflow| workflow.sdk_app_id.as_deref()),
                workspace,
                &sdk_state,
                match input.scope {
                    Scope::Project => "project",
                    Scope::Builtin => "builtin",
                },
            )?),
            // The local editable definition is useful before SDK installation.
            // Running still requires the full SDK and a validated native binding.
            Err(_) => None,
        }
    } else {
        existing.and_then(|workflow| workflow.sdk_app_id.clone())
    };
    let saved = SavedWorkflow {
        id: identity.clone(),
        scope: input.scope,
        version: existing.map_or(input.expected_version.unwrap_or(0) + 1, |workflow| {
            workflow.version + 1
        }),
        definition: input.definition,
        updated_at: store::timestamp(),
        sdk_app_id: app_id,
    };
    workflows.retain(|workflow| workflow.id != identity);
    workflows.push(saved.clone());
    persist(&directory, &workflows)?;
    Ok(saved)
}

pub fn promote(
    env: &Env,
    workspace: &Path,
    id: &str,
    expected_version: u64,
) -> Result<SavedWorkflow, String> {
    validation::identity(id)?;
    let project = directory(env, workspace, Scope::Project)?;
    let _lock = lock(&project)?;
    let workflows = read(&project)?;
    let workflow = workflows
        .iter()
        .find(|workflow| workflow.id == id)
        .ok_or("Saved project workflow was not found")?;
    if workflow.version != expected_version {
        return Err("Saved workflow changed; reload it before promoting".into());
    }
    let builtin = read(&directory(env, workspace, Scope::Builtin)?)?;
    let existing = builtin.iter().find(|workflow| workflow.id == id);
    let saved = save(
        env,
        workspace,
        SaveInput {
            id: Some(id.into()),
            scope: Scope::Builtin,
            definition: workflow.definition.clone(),
            expected_version: existing.map(|workflow| workflow.version),
        },
    )?;
    Ok(saved)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn listing_does_not_populate_workflow_library() {
        let temp = std::env::temp_dir().canonicalize().unwrap();
        let root = temp.join(store::id("workflow-library").unwrap());
        let env = Env::new(
            root.join("private"),
            root.join("resources"),
            None,
            "test".into(),
        );
        // A real project state directory requires an existing workspace.
        std::fs::create_dir_all(&root).unwrap();
        let library = list(&env, &root).unwrap();
        assert!(library.project.is_empty());
        assert!(library.builtin.is_empty());
        assert!(!root
            .join(".openscience/workflow-library/library.json")
            .exists());
        assert!(!root.join("private/workflows/library.json").exists());
        assert_eq!(root.parent(), Some(temp.as_path()));
        std::fs::remove_dir_all(root).unwrap();
    }
}
