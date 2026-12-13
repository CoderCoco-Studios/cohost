//! `GET /config/schema`, `GET /config/:section` and `PUT /config/:section`, answered as the Node server's `settings.ts` answers them
//! (DSRV-RTE-044 to -057): the section editor over the settings store, served on the full surface only.
use crate::access::pass;
use crate::body::read_text;
use crate::bus::BoxFut;
use crate::events::{Json, Text, number_text};
use crate::guards::Target;
use crate::js::decode_uri_component;
use crate::reads::store_failure;
use crate::routes::{App, Fail, blocking, to_the_end};
use crate::settings::{
    body_issue, expected_revision, json_reply, obj, refused_write, s, write_failed,
};
use crate::storewrite::{
    boundary_text, from_boundary, from_boundary_text, write_once, write_with_retry,
};
use axum::body::Body;
use axum::http::request::Parts;
use axum::http::{Method, StatusCode};
use axum::response::Response;
use cohost_config::editor::{section_json_schema, section_presentation, section_secrets};
use cohost_config::presentation::presentation;
use cohost_control::manifest::service_manifest;
use cohost_store::error::StoreError;
use cohost_store::json_api::{change_from_json, write_options_from_json};
use cohost_store::store::{Store, WriteResult};
use serde_json::{Map, Value};
use std::sync::{Arc, Mutex};

/// A stored avatar model that loads, with its version (DASH-AV-MDL-004).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loadable {
    pub name: String,
    pub version: String,
}

/// The `renderer` section's values the applied view takes (DASH-AV-AVR-023, DASH-AV-AVR-024).
#[derive(Debug, Clone, PartialEq)]
pub struct Framing {
    pub model: String,
    pub zoom: f64,
    pub offset_y: f64,
    pub turn: f64,
}

/// What a `renderer` save does once its model check has the models that load: the save itself, which answers and says whether it committed.
pub type RendererSave<'a> =
    Box<dyn FnOnce(Vec<Loadable>) -> BoxFut<'a, Result<Outcome, Fail>> + Send + 'a>;

/// The answer of a save and, when it committed, what the committed save leaves the host to follow up.
pub struct Outcome {
    pub response: Response,
    pub committed: Option<Committed>,
}

/// A committed save that is no dry run: the `renderer` section's model and framing for a `renderer` save, `None` for any other.
pub struct Committed {
    pub framing: Option<Framing>,
}

/// What the config routes take from the parts of the server later slices build (DSRV-RTE-054): the isolation overrides the running
/// units were started with, the `renderer` save with the avatar model store and the applied view's lock, and the stack's re-derivation
/// after any other committed save. The defaults are those of a server with no model installed and no stack status.
pub trait ConfigHost: Send + Sync {
    /// The override name to the ids of the running units, in manifest order, whose container was started with it, for the units that
    /// declare `section` (MOD-CFG-018).
    fn running_overrides(&self, _section: &str) -> Map<String, Value> {
        Map::new()
    }
    /// A save of `renderer`, a dry run included. As the Node server's applied view runs it (`applied.lock.run`), the host takes its
    /// lock for the whole span: it lists the models the avatar model store lists without an `error`, off the runtime's async threads
    /// (the listing reads the disk), passes them to `save`, which checks the revision, the edit, the model and the write, and then, when
    /// `save` committed, sets the applied view from `Committed::framing` (DASH-AV-AVR-024) and reads the stack's derivation again
    /// (DASH-HOST-STACK-018), still inside the lock; it answers with `Outcome::response`. Saves of other sections do not take the lock.
    /// The default lists no model and follows no save.
    fn renderer_save<'a>(&'a self, save: RendererSave<'a>) -> BoxFut<'a, Result<Response, Fail>> {
        Box::pin(async move { Ok(save(Vec::new()).await?.response) })
    }
    /// A committed save of a section other than `renderer`, or a committed secret write: the stack's derivation is read again
    /// (DASH-HOST-STACK-018).
    fn saved<'a>(&'a self) -> BoxFut<'a, ()> {
        Box::pin(async {})
    }
}

/// The host of a server with no model installed and no stack status.
pub struct NoHost;

impl ConfigHost for NoHost {}

/// The default host, as the app state holds it.
pub fn no_host() -> Arc<dyn ConfigHost> {
    Arc::new(NoHost)
}

// ------------------------------------------------------------------------------------------------------------ the routes

const PREFIX: &str = "/config/";

/// The name under `/config/`, decoded as `decodeURIComponent` decodes it; `None` where that throws.
fn decoded_name(target: &Target) -> Option<String> {
    decode_uri_component(&target.path[PREFIX.len()..])
}

/// Whether a request is one the config routes answer: any method for a name that does not decode (DSRV-RTE-044), and otherwise a `GET`
/// of any name or a `PUT`, which also answer the 404 of an undeclared name (DSRV-RTE-045); any other method falls through to the 404
/// of DASH-SRV-HTTP-003 (DSRV-RTE-046).
// @spec DSRV-RTE-044, DSRV-RTE-046
pub fn is_config_route(parts: &Parts, target: &Target) -> bool {
    if !target.path.starts_with(PREFIX) {
        return false;
    }
    match decoded_name(target) {
        None => true,
        Some(_) => parts.method == Method::GET || parts.method == Method::PUT,
    }
}

/// The distinct `config` entries of the manifest's units in manifest order, then `dashboard`, `renderer`, `stack` and
/// `desktop_audio`, which no unit's start-up configuration reads (MOD-CFG-001, CFG-SCH-122).
// @spec DSRV-RTE-045
pub fn declared_sections() -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for unit in service_manifest() {
        for section in unit.config {
            if !out.contains(section) {
                out.push(section);
            }
        }
    }
    out.extend(["dashboard", "renderer", "stack", "desktop_audio"]);
    out
}

/// The ids of the units that declare `section`, in manifest order.
fn readers(section: &str) -> Vec<&'static str> {
    service_manifest()
        .iter()
        .filter(|u| u.config.contains(&section))
        .map(|u| u.id)
        .collect()
}

fn unknown_section() -> Response {
    json_reply(
        StatusCode::NOT_FOUND,
        &obj(vec![
            ("ok", Json::Bool(false)),
            ("detail", s("unknown section")),
        ]),
    )
}

/// The answer to a request `is_config_route` accepted.
// @spec DSRV-RTE-044, DSRV-RTE-045
pub async fn handle_config(
    app: &Arc<App>,
    parts: &Parts,
    body: Body,
    target: &Target,
) -> Result<Response, Fail> {
    let Some(name) = decoded_name(target) else {
        return Ok(unknown_section());
    };
    if parts.method == Method::GET && name == "schema" {
        return schema().await;
    }
    if !declared_sections().contains(&name.as_str()) {
        return Ok(unknown_section());
    }
    if parts.method == Method::GET {
        return read(app, &name).await;
    }
    put(app, parts, body, target, name).await
}

fn failure(e: impl std::fmt::Display) -> Fail {
    Fail::Error(format!("Error: {e}"))
}

/// The members of `base` and then those of `more`, a member of `more` that `base` holds replacing it in its place, as `{...base, ...more}`.
fn spread(mut base: Vec<(Text, Json)>, more: Vec<(Text, Json)>) -> Json {
    for (k, v) in more {
        match base.iter_mut().find(|(have, _)| *have == k) {
            Some(slot) => slot.1 = v,
            None => base.push((k, v)),
        }
    }
    Json::Obj(base)
}

fn members(value: Json) -> Vec<(Text, Json)> {
    match value {
        Json::Obj(m) => m,
        _ => Vec::new(),
    }
}

fn key(name: &str) -> Text {
    Text::from(name)
}

/// `GET /config/schema`.
// @spec DSRV-RTE-058
async fn schema() -> Result<Response, Fail> {
    let built = blocking(|| -> Result<Json, Fail> {
        let groups = from_boundary(&presentation()["groups"]).map_err(failure)?;
        let mut sections = Vec::new();
        for path in declared_sections() {
            let presentation = section_presentation(path).map_err(failure)?;
            let services: Vec<Json> = readers(path).into_iter().map(s).collect();
            let secrets: Vec<Json> = section_secrets(path)
                .map_err(failure)?
                .iter()
                .map(|x| s(x))
                .collect();
            let schema = section_json_schema(path).map_err(failure)?;
            let own = vec![
                (key("services"), Json::Arr(services)),
                (key("schema"), from_boundary(&schema).map_err(failure)?),
                (key("secrets"), Json::Arr(secrets)),
            ];
            let head = vec![(key("path"), s(path))];
            let presented = members(from_boundary(&presentation).map_err(failure)?);
            sections.push(spread(members(spread(head, presented)), own));
        }
        Ok(obj(vec![
            ("groups", groups),
            ("sections", Json::Arr(sections)),
        ]))
    })
    .await??;
    Ok(json_reply(StatusCode::OK, &built))
}

/// The revision, the settings tree and the names of the credentials the store holds.
type StoreRead = (i64, Map<String, Value>, Vec<String>);

/// What a read of a section needs of the store, taken under one lock: the revision, the settings tree and the credentials it holds.
fn read_store(store: &Arc<Mutex<Store>>) -> Result<StoreRead, StoreError> {
    let store = store.lock().unwrap_or_else(|e| e.into_inner());
    Ok((
        store.revision()?,
        store.settings_tree()?,
        store.secret_paths()?,
    ))
}

/// The names as a JSON array of strings.
fn names_text(names: &[String]) -> String {
    Value::Array(names.iter().map(|n| Value::String(n.clone())).collect()).to_string()
}

/// `GET /config/:section`: the store's revision as `etag` and the crate's read of the section.
// @spec DSRV-RTE-059
async fn read(app: &Arc<App>, name: &str) -> Result<Response, Fail> {
    let store = app.store.clone();
    let (revision, tree, secrets) = blocking(move || read_store(&store))
        .await?
        .map_err(|e| store_failure(&e))?;
    let running = app.host.running_overrides(name);
    let name = name.to_string();
    let read = blocking(move || {
        cohost_config::json_api::read_section(
            &Value::Object(tree).to_string(),
            &name,
            &names_text(&secrets),
            &Value::Object(running).to_string(),
        )
        .map(|text| (name, text))
    })
    .await?
    .map_err(|e| failure(e.message))?;
    let rest = from_boundary_text(&read.1).map_err(failure)?;
    Ok(json_reply(
        StatusCode::OK,
        &spread(
            vec![
                (key("section"), s(&read.0)),
                (key("etag"), s(&revision.to_string())),
            ],
            members(rest),
        ),
    ))
}

/// The shape of the body of `PUT /config/:section`: `{etag, values, remove?}`.
struct Edit {
    etag: Text,
    values: Json,
    remove: Vec<Json>,
}

fn shape(input: &Json) -> Option<Edit> {
    let Some(Json::Str(etag)) = input.get("etag") else {
        return None;
    };
    let values @ Json::Obj(_) = input.get("values")? else {
        return None;
    };
    let remove = match input.get("remove") {
        None => Vec::new(),
        Some(Json::Arr(list)) if list.iter().all(|p| matches!(p, Json::Str(_))) => list.clone(),
        Some(_) => return None,
    };
    Some(Edit {
        etag: etag.clone(),
        values: values.clone(),
        remove,
    })
}

/// `PUT /config/:section` for a declared section.
// @spec DSRV-RTE-048, DSRV-RTE-042
async fn put(
    app: &Arc<App>,
    parts: &Parts,
    body: Body,
    target: &Target,
    name: String,
) -> Result<Response, Fail> {
    // A dry run (the first `dryRun` parameter is exactly `1`) writes nothing and is not gated; every other save passes the one gate.
    let dry_run = target.param("dryRun") == Some("1");
    if !dry_run
        && let Some(refusal) = pass(&app.gate, &crate::access::Asked::of(parts), false).await?
    {
        return Ok(refusal);
    }
    let raw = read_text(&parts.headers, body).await?;
    let Some(input) = Json::parse(&raw) else {
        return Ok(body_issue("the body is not JSON"));
    };
    let Some(edit) = shape(&input) else {
        return Ok(body_issue(
            "the body must be { etag: string, values: object, remove?: string[] }",
        ));
    };
    let app = app.clone();
    // From here the work ends whether or not the client stays (DSRV-RTE-042).
    to_the_end(async move { save(&app, &name, dry_run, edit).await }).await
}

/// The model check of DSRV-RTE-055: the issue text for `model`, or `None` when it is blank or names a model that loads.
fn model_issue(models: &[Loadable], model: &Text) -> Option<Text> {
    if model.is_empty() {
        return None;
    }
    if let Some(m) = model.as_str()
        && models.iter().any(|l| l.name.eq_ignore_ascii_case(m))
    {
        return None;
    }
    let units = |t: &Text| -> Vec<u16> {
        match t {
            Text::Utf8(x) => x.encode_utf16().collect(),
            Text::Wide(u) => u.clone(),
        }
    };
    let mut message: Vec<u16> =
        "renderer.model must be empty or the name of a stored model that loads; "
            .encode_utf16()
            .collect();
    message.extend(units(model));
    message.extend(" is not one".encode_utf16());
    Some(Text::from_units(message))
}

/// `Number(value)` for the values the saved section can hold: a committed `renderer` save holds numbers at `zoom`, `offset_y` and
/// `turn`, since the store refuses any other type there, and the answer of a save that does not commit never reaches the host.
fn number(value: Option<&Json>) -> f64 {
    match value {
        Some(Json::Num(n)) => *n,
        _ => f64::NAN,
    }
}

/// The `renderer` section as the edited file would hold it: its model and framing (DASH-AV-AVR-024). The crate's section read and the
/// tree's copy run on the blocking pool.
async fn framing_of(tree: Map<String, Value>, doc: Json) -> Result<(Framing, Text), Fail> {
    blocking(move || framing_in(tree, &doc)).await?
}

fn framing_in(mut tree: Map<String, Value>, doc: &Json) -> Result<(Framing, Text), Fail> {
    if matches!(doc, Json::Null) {
        tree.remove("renderer");
    } else {
        let doc = cohost_config::json_text::parse(&boundary_text(doc)).map_err(failure)?;
        tree.insert("renderer".into(), doc);
    }
    let read = cohost_config::json_api::read_section(
        &Value::Object(tree).to_string(),
        "renderer",
        "[]",
        "{}",
    )
    .map_err(|e| failure(e.message))?;
    let read = from_boundary_text(&read).map_err(failure)?;
    let value = |k: &str| {
        read.get("keys")
            .and_then(|keys| keys.get(k))
            .and_then(|e| e.get("value"))
    };
    let model = match value("model") {
        Some(Json::Str(m)) => m.clone(),
        _ => Text::from(""),
    };
    let framing = Framing {
        model: model.as_str().unwrap_or_default().to_string(),
        zoom: number(value("zoom")),
        offset_y: number(value("offset_y")),
        turn: number(value("turn")),
    };
    Ok((framing, model))
}

/// The save of `PUT /config/:section` once its body is read, in the order of `settings.ts`: a `renderer` save runs inside the host's
/// lock with the models that load, any other section's without it.
// @spec DSRV-RTE-049, DSRV-RTE-050, DSRV-RTE-052, DSRV-RTE-053, DSRV-RTE-055, DSRV-RTE-060, DSRV-RTE-061, DSRV-RTE-062, DSRV-RTE-063, DSRV-RTE-064
async fn save(app: &App, name: &str, dry_run: bool, edit: Edit) -> Result<Response, Fail> {
    if name == "renderer" {
        let save: RendererSave<'_> =
            Box::new(move |models| Box::pin(run_save(app, name, dry_run, edit, models)));
        return app.host.renderer_save(save).await;
    }
    let outcome = run_save(app, name, dry_run, edit, Vec::new()).await?;
    if outcome.committed.is_some() {
        app.host.saved().await;
        // The helper's entry shows the stored device and autostart: a save of them is pushed, and starts nothing (DASH-HOST-HELPER-009).
        if name == "desktop_audio" {
            app.helpers.settings_changed().await;
        }
    }
    Ok(outcome.response)
}

/// The revision check, the edit, the model check and the write, against the models that load now.
async fn run_save(
    app: &App,
    name: &str,
    dry_run: bool,
    edit: Edit,
    models: Vec<Loadable>,
) -> Result<Outcome, Fail> {
    let refused = |response: Response| Outcome {
        response,
        committed: None,
    };
    let store = app.store.clone();
    let (revision, tree, secrets) = blocking(move || read_store(&store))
        .await?
        .map_err(|e| store_failure(&e))?;
    let expected = edit.etag.as_str().map_or(-1.0, expected_revision);
    if expected != revision as f64 {
        return Ok(refused(json_reply(
            StatusCode::CONFLICT,
            &obj(vec![
                ("ok", Json::Bool(false)),
                ("etag", s(&revision.to_string())),
            ]),
        )));
    }
    let running = Value::Object(app.host.running_overrides(name)).to_string();
    let applied = {
        let (tree_text, name, values) = (
            Value::Object(tree.clone()).to_string(),
            name.to_string(),
            boundary_text(&edit.values),
        );
        let remove = Json::Arr(edit.remove).stringify();
        let secrets = names_text(&secrets);
        blocking(move || {
            cohost_config::json_api::apply_section(
                &tree_text, &name, &values, &remove, &secrets, &running,
            )
        })
        .await?
        .map_err(|e| failure(e.message))?
    };
    let applied = from_boundary_text(&applied).map_err(failure)?;
    if !matches!(applied.get("ok"), Some(Json::Bool(true))) {
        let issues = applied.get("issues").cloned().unwrap_or(Json::Null);
        return Ok(refused(json_reply(
            StatusCode::BAD_REQUEST,
            &obj(vec![("ok", Json::Bool(false)), ("issues", issues)]),
        )));
    }
    let doc = applied.get("doc").cloned().unwrap_or(Json::Null);
    let warnings = applied
        .get("warnings")
        .cloned()
        .unwrap_or(Json::Arr(vec![]));
    let framing = if name == "renderer" {
        let (framing, model) = framing_of(tree, doc.clone()).await?;
        if let Some(message) = model_issue(&models, &model) {
            let issue = obj(vec![
                ("path", s("renderer.model")),
                ("message", Json::Str(message)),
            ]);
            return Ok(refused(json_reply(
                StatusCode::BAD_REQUEST,
                &obj(vec![
                    ("ok", Json::Bool(false)),
                    ("issues", Json::Arr(vec![issue])),
                ]),
            )));
        }
        Some(framing)
    } else {
        None
    };
    let written = write_sections(app, name, &doc, expected, dry_run).await;
    let committed = match written {
        Err(e) => return Ok(refused(write_failed(&e))),
        Ok(result) => {
            if let Some(refusal) = refused_write(&result) {
                return Ok(refused(refusal));
            }
            match result {
                WriteResult::Committed { revision } => revision,
                _ => unreachable!("a refused write returned above"),
            }
        }
    };
    if dry_run {
        return Ok(refused(json_reply(
            StatusCode::OK,
            &obj(vec![
                ("ok", Json::Bool(true)),
                ("dryRun", Json::Bool(true)),
                ("warnings", warnings),
            ]),
        )));
    }
    let running = app.feed.running_units();
    let restart: Vec<Json> = readers(name)
        .into_iter()
        .filter(|id| running.iter().any(|r| r == id))
        .map(s)
        .collect();
    Ok(Outcome {
        response: json_reply(
            StatusCode::OK,
            &obj(vec![
                ("ok", Json::Bool(true)),
                ("etag", s(&committed.to_string())),
                ("restart", Json::Arr(restart)),
                ("warnings", warnings),
            ]),
        ),
        committed: Some(Committed { framing }),
    })
}

/// The store's one write of `{sections: {<name>: <doc>}}` against `expected`: once in dry-run mode for a dry run, with retry otherwise.
async fn write_sections(
    app: &App,
    name: &str,
    doc: &Json,
    expected: f64,
    dry_run: bool,
) -> Result<WriteResult, StoreError> {
    let change = boundary_text(&obj(vec![("sections", obj(vec![(name, doc.clone())]))]));
    // A revision JSON cannot write (past the range of a double) is `null`, which equals no revision, as `JSON.stringify` writes it.
    let expected_text = number_text(expected).unwrap_or_else(|| "null".into());
    let options = if dry_run {
        format!(r#"{{"expectedRevision":{expected_text},"dryRun":true}}"#)
    } else {
        format!(r#"{{"expectedRevision":{expected_text}}}"#)
    };
    let change = change_from_json(&change)?;
    let options = write_options_from_json(&options)?;
    if dry_run {
        write_once(&app.store, change, options).await
    } else {
        write_with_retry(&app.store, &app.busy_wait, change, options).await
    }
}
