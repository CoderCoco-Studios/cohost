//! Projections (settings-store STORE-PROJ-*): what a unit may read of the settings, written as plain JSON for the unit's container to
//! mount read-only at `/app/config` and for a host-run unit to read through its `--config-dir` argument. A projection holds the
//! stored sections the unit's manifest entry declares and the documents it declares, never a credential, a key or a verifier.

use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use cohost_config::atomic::write_file_atomic;
use cohost_config::models::OLLAMA_MODEL_SECTIONS;
use cohost_config::projection::{PROJECTION_FILE, PROJECTION_FORMAT};
use cohost_config::units::UNIT_SETTINGS;
use rusqlite::Connection;
use serde_json::{Map, Value, json};

use crate::error::StoreError;
use crate::store::{
    StackRead, Store, Vault, config_error, read_document, read_sections, revision_of, stack_read_in,
};

/// What a projection is written for: a unit's id and Compose name, and the sections and documents it declares.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectionUnit {
    pub id: String,
    pub compose_name: String,
    pub config: Vec<String>,
    pub documents: Vec<String>,
}

fn strings(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_string()).collect()
}

/// The projection of the `models` container (STORE-PROJ-005): the sections `ollama_models` reads, no document.
pub fn models_projection() -> ProjectionUnit {
    ProjectionUnit {
        id: "models".into(),
        compose_name: "models".into(),
        config: strings(&OLLAMA_MODEL_SECTIONS),
        documents: Vec::new(),
    }
}

/// The directory every projection is written under: `data/projections` under the workspace root `root` (STORE-PROJ-002).
pub fn projections_dir(root: &Path) -> PathBuf {
    root.join("data").join("projections")
}

/// One unit's projection directory, the one its container mounts at `/app/config`.
pub fn projection_dir(root: &Path, compose_name: &str) -> PathBuf {
    projections_dir(root).join(compose_name)
}

fn is_unit_name(n: &str) -> bool {
    !n.is_empty()
        && n.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn is_link(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink())
}

/// The units that get a projection: every unit that declares a section or a document, then the `models` container.
pub fn projected_units() -> Vec<ProjectionUnit> {
    let mut units: Vec<ProjectionUnit> = UNIT_SETTINGS
        .iter()
        .filter(|u| !u.config.is_empty() || !u.documents.is_empty())
        .map(|u| ProjectionUnit {
            id: u.id.into(),
            compose_name: u.compose_name.into(),
            config: strings(u.config),
            documents: strings(u.documents),
        })
        .collect();
    units.push(models_projection());
    units
}

/// The projections of every unit that declares the `personality` document (STORE-PROJ-006, STORE-OUT-002).
pub fn personality_units() -> Vec<ProjectionUnit> {
    projected_units()
        .into_iter()
        .filter(|u| u.documents.iter().any(|d| d == "personality"))
        .collect()
}

/// The projections of every unit that declares the `expressions` document (STORE-PROJ-007): the ones an emotion map save rewrites.
// @spec STORE-PROJ-007
pub fn expressions_units() -> Vec<ProjectionUnit> {
    projected_units()
        .into_iter()
        .filter(|u| u.documents.iter().any(|d| d == "expressions"))
        .collect()
}

fn projection_in(c: &Connection, unit: &ProjectionUnit) -> Result<Value, StoreError> {
    let stored = read_sections(c)?;
    let mut sections = Map::new();
    for path in &unit.config {
        sections.insert(
            path.clone(),
            stored.get(path).cloned().unwrap_or(Value::Null),
        );
    }
    let mut documents = Map::new();
    for name in &unit.documents {
        if let Some(body) = read_document(c, name)? {
            let value = if name == "personality" {
                Value::String(body)
            } else {
                serde_json::from_str(&body).map_err(|e| {
                    StoreError::new("damaged", format!("documents.{name} is not JSON: {e}"))
                })?
            };
            documents.insert(name.clone(), value);
        }
    }
    Ok(
        json!({"format": PROJECTION_FORMAT, "unit": unit.id, "revision": revision_of(c)?, "sections": sections, "documents": documents}),
    )
}

/// The projection of `unit` from the store (STORE-PROJ-001): each declared section as stored (sparse; `null` for a declared section the
/// store does not hold, so its schema default applies), each declared document the store holds, and the revision.
// @spec STORE-PROJ-001
pub fn projection_of(store: &mut Store, unit: &ProjectionUnit) -> Result<Value, StoreError> {
    store.db.read(|c| projection_in(c, unit))
}

/// Writes the projections of `only` (default every projected unit, STORE-PROJ-003) under the workspace root `root`, from one read
/// transaction: `data/projections/<composeName>/settings.json`, the directory created with mode 0700, the file written with mode 0600
/// through a temporary file in the same directory and a rename (STORE-PROJ-002). When `only` is not given, each directory under
/// `data/projections/` that names none of them is removed. A Compose name outside lower-case letters, digits and hyphens, or a
/// directory that is a symbolic link, fails before anything is written, naming it.
// @spec STORE-PROJ-002, STORE-PROJ-003, STORE-PROJ-005, DEPLOY-SECRET-010
pub fn write_projections(
    store: &mut Store,
    root: &Path,
    only: Option<&[ProjectionUnit]>,
) -> Result<(), StoreError> {
    project(store, root, only, false).map(|_| ())
}

/// The stack read and every unit's projection from one read transaction, so the Compose choices and the files the containers mount come
/// from one revision (STORE-PROJ-003, STORE-SET-008); writes the projections and returns the stack read.
// @spec STORE-PROJ-003, STORE-SET-008
pub fn project_stack(store: &mut Store, root: &Path) -> Result<StackRead, StoreError> {
    project(store, root, None, true).map(|r| r.expect("the stack read was asked for"))
}

fn project(
    store: &mut Store,
    root: &Path,
    only: Option<&[ProjectionUnit]>,
    with_stack: bool,
) -> Result<Option<StackRead>, StoreError> {
    let units: Vec<ProjectionUnit> = only.map_or_else(projected_units, <[ProjectionUnit]>::to_vec);
    let base = projections_dir(root);
    for u in &units {
        if !is_unit_name(&u.compose_name) {
            return Err(StoreError::new(
                "usage",
                format!(
                    "cannot write the projection of {:?}: not a unit name (lower-case letters, digits and hyphens)",
                    u.compose_name
                ),
            ));
        }
    }
    let mut dirs = vec![root.join("data"), base.clone()];
    dirs.extend(units.iter().map(|u| projection_dir(root, &u.compose_name)));
    if let Some(d) = dirs.iter().find(|d| is_link(d)) {
        return Err(StoreError::new(
            "usage",
            format!(
                "cannot write the projections: {} is a symbolic link",
                d.display()
            ),
        ));
    }
    let (key, problem) = (store.key, store.key_problem.clone());
    let (store_id, file) = (store.store_id.clone(), store.file.clone());
    let (stack, all): (Option<StackRead>, Vec<(ProjectionUnit, Value)>) = store.db.read(|c| {
        let stack = if with_stack {
            let vault = Vault {
                key: key.as_ref(),
                problem: problem.as_ref(),
                store_id: &store_id,
                file: &file,
            };
            Some(stack_read_in(c, &vault)?)
        } else {
            None
        };
        let all = units
            .iter()
            .map(|u| Ok((u.clone(), projection_in(c, u)?)))
            .collect::<Result<_, StoreError>>()?;
        Ok((stack, all))
    })?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&base)?;
    for (u, projection) in &all {
        let dir = projection_dir(root, &u.compose_name);
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)?;
        write_file_atomic(
            &dir.join(PROJECTION_FILE),
            &format!("{projection}\n"),
            Some(0o600),
        )
        .map_err(config_error)?;
    }
    if only.is_none() {
        for entry in fs::read_dir(&base)?.filter_map(Result::ok) {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !units.iter().any(|u| u.compose_name == name) {
                let p = entry.path();
                if fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir()) {
                    fs::remove_dir_all(&p)?;
                } else {
                    fs::remove_file(&p)?;
                }
            }
        }
    }
    Ok(stack)
}

impl ProjectionUnit {
    pub fn from_json(v: &Value) -> Result<ProjectionUnit, StoreError> {
        let text = |k: &str| {
            v.get(k)
                .and_then(Value::as_str)
                .map(String::from)
                .ok_or_else(|| StoreError::new("usage", format!("a projection unit needs {k}")))
        };
        let list = |k: &str| -> Result<Vec<String>, StoreError> {
            v.get(k)
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|s| s.as_str().map(String::from))
                        .collect()
                })
                .ok_or_else(|| StoreError::new("usage", format!("a projection unit needs {k}")))
        };
        Ok(ProjectionUnit {
            id: text("id")?,
            compose_name: text("composeName")?,
            config: list("config")?,
            documents: list("documents")?,
        })
    }

    pub fn to_json(&self) -> Value {
        json!({"id": self.id, "composeName": self.compose_name, "config": self.config, "documents": self.documents})
    }
}
