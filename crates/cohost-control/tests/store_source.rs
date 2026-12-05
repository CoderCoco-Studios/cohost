//! The settings store as the control plane's credential source (CTRL-RUNTIME-019 to -022, STORE-PROJ-003, STORE-DLV-002, STORE-DLV-006), over a real
//! store in a temporary directory. Ported from the `storeSource` cases of `provision.test.ts`.
use cohost_control::provision::{
    ComposeProvisioner, CredentialSource, Provisioner, ProvisionerOptions,
};
use cohost_control::store_source::StoreSource;
use cohost_store::store::{Notice, Store, StoreChange, StoreOptions, WriteOptions, WriteResult};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

struct World {
    _base: tempfile::TempDir,
    data: PathBuf,
    key: PathBuf,
    root: PathBuf,
}

fn options(data: &Path, key: &Path) -> StoreOptions {
    let mut o = StoreOptions::new(data);
    o.key_file = Some(key.to_path_buf());
    o.notice = Some(Notice {
        is_tty: false,
        write: Box::new(|_| {}),
        warn: Box::new(|_| {}),
    });
    o.warn = Some(Box::new(|_| {}));
    o.seed = false;
    o
}

fn base_sections() -> Value {
    json!({
        "cohost": {"name": "Coco", "streamer": "Sam"},
        "llm": {"model": "m", "embed_model": "e"},
        "vision": {"obs": {}},
        "avatar": {"vtube_studio": {}, "vmc": {}},
    })
}

fn committed(r: WriteResult) {
    assert!(matches!(r, WriteResult::Committed { .. }), "not committed");
}

/// A sandboxed store holding a few credentials, and a workspace root for the projections.
fn world(extra_sections: Value, secrets: &[(&str, &str)]) -> World {
    let base = tempfile::tempdir().unwrap();
    let data = base.path().join("data-store");
    let keys = base.path().join("key");
    std::fs::create_dir_all(&keys).unwrap();
    std::fs::set_permissions(&keys, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let key = keys.join("master.key");
    let mut s = Store::open(&options(&data, &key)).unwrap();
    let mut sections = base_sections().as_object().unwrap().clone();
    sections.extend(extra_sections.as_object().cloned().unwrap_or_default());
    let change = StoreChange {
        sections: Some(sections),
        secrets: Some(
            secrets
                .iter()
                .map(|(k, v)| (k.to_string(), Some(v.to_string())))
                .collect::<BTreeMap<_, _>>(),
        ),
        ..StoreChange::default()
    };
    committed(s.write(&change, &WriteOptions::default()).unwrap());
    drop(s);
    let root = base.path().join("ws");
    World {
        _base: base,
        data,
        key,
        root,
    }
}

fn source(w: &World) -> StoreSource {
    let (data, key) = (w.data.clone(), w.key.clone());
    StoreSource::new(w.root.clone(), Arc::new(move || options(&data, &key)))
}

const SECRETS: &[(&str, &str)] = &[
    ("llm.openai.api_key", "sk-llm-secret"),
    ("voice.pocket.hf_token", "hf-secret"),
];

// @spec STORE-PROJ-003
#[tokio::test]
async fn project_writes_every_units_projection_and_returns_the_stack_read() {
    let w = world(json!({}), SECRETS);
    let read = source(&w).project().await.unwrap();
    let cortex =
        std::fs::read_to_string(w.root.join("data/projections/cortex/settings.json")).unwrap();
    assert!(
        !cortex.contains("sk-llm-secret"),
        "a projection holds no credential"
    );
    assert!(
        w.root
            .join("data/projections/models/settings.json")
            .exists()
    );
    assert!(read.credentials.contains(&"llm.openai.api_key".to_string()));
    assert!(read.config["vision"].is_object());
    assert!(
        !format!("{read:?}").contains("sk-llm-secret"),
        "the stack read names the credentials that are set, never a value"
    );
}

// @spec STORE-DLV-002
#[tokio::test]
async fn message_is_a_units_credentials_as_text_and_none_for_a_unit_that_gets_none() {
    let w = world(json!({}), SECRETS);
    let s = source(&w);
    let text = s
        .message("cortex")
        .await
        .unwrap()
        .expect("cortex reads the model keys");
    let m: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(m["unit"], "cortex");
    assert_eq!(m["credentials"]["llm.openai.api_key"], "sk-llm-secret");
    assert_eq!(
        s.message("redis").await.unwrap(),
        None,
        "a compose-only unit gets no message"
    );
    assert_eq!(s.message("not-a-unit").await.unwrap(), None);
}

// @spec STORE-DLV-006
#[tokio::test]
async fn the_pocket_token_is_the_stored_one_and_empty_when_none_is_stored() {
    let w = world(json!({}), SECRETS);
    assert_eq!(source(&w).pocket_token().await.unwrap(), "hf-secret");
    let none = world(json!({}), &[]);
    assert_eq!(source(&none).pocket_token().await.unwrap(), "");
}

// @spec STORE-PROJ-003
#[tokio::test]
async fn a_projection_that_cannot_be_written_is_an_error_naming_the_reason_and_no_value() {
    let w = world(json!({}), SECRETS);
    std::fs::create_dir_all(w.root.parent().unwrap()).unwrap();
    std::fs::write(&w.root, "a file where the workspace root belongs").unwrap();
    let e = source(&w).project().await.unwrap_err();
    assert!(!e.is_empty());
    assert!(!e.contains("sk-llm-secret"), "{e}");
}

/// A source over the world's store that counts how often it builds the options, which it does once per open.
fn counting_source(w: &World) -> (StoreSource, Arc<AtomicUsize>) {
    let opens = Arc::new(AtomicUsize::new(0));
    let (data, key, n) = (w.data.clone(), w.key.clone(), opens.clone());
    let s = StoreSource::new(
        w.root.clone(),
        Arc::new(move || {
            n.fetch_add(1, Ordering::SeqCst);
            options(&data, &key)
        }),
    );
    (s, opens)
}

// @spec CTRL-RUNTIME-019
#[tokio::test]
async fn the_store_is_opened_at_the_first_call_and_every_later_call_uses_that_open_store() {
    let w = world(json!({}), SECRETS);
    let (s, opens) = counting_source(&w);
    assert_eq!(
        opens.load(Ordering::SeqCst),
        0,
        "building the source opens nothing"
    );
    assert_eq!(s.pocket_token().await.unwrap(), "hf-secret");
    assert_eq!(
        opens.load(Ordering::SeqCst),
        1,
        "the first call opens the store"
    );
    s.project().await.unwrap();
    assert!(s.message("cortex").await.unwrap().is_some());
    assert_eq!(s.pocket_token().await.unwrap(), "hf-secret");
    assert_eq!(
        opens.load(Ordering::SeqCst),
        1,
        "an open store is kept for the process"
    );
}

// @spec CTRL-RUNTIME-020
#[tokio::test]
async fn a_store_that_could_not_be_opened_is_tried_again_at_the_next_call() {
    let w = world(json!({}), SECRETS);
    let opens = Arc::new(AtomicUsize::new(0));
    let (data, key, n) = (w.data.clone(), w.key.clone(), opens.clone());
    let s = StoreSource::new(
        w.root.clone(),
        Arc::new(move || {
            if n.fetch_add(1, Ordering::SeqCst) == 0 {
                // The first open has no master key to read and may not create one.
                let mut o = options(&data, &data.join("no-such-key"));
                o.create_key = false;
                o
            } else {
                options(&data, &key)
            }
        }),
    );
    let e = s.pocket_token().await.unwrap_err();
    assert!(
        !e.is_empty(),
        "the first open fails with the store's message"
    );
    assert_eq!(
        s.pocket_token().await.unwrap(),
        "hf-secret",
        "the next call opens again"
    );
    assert_eq!(s.pocket_token().await.unwrap(), "hf-secret");
    assert_eq!(
        opens.load(Ordering::SeqCst),
        2,
        "the store opened at the second try is kept"
    );
}

// @spec CTRL-RUNTIME-021
#[tokio::test]
async fn close_closes_the_store_and_the_next_call_opens_it_again() {
    let w = world(json!({}), SECRETS);
    let (s, opens) = counting_source(&w);
    s.close();
    assert_eq!(
        opens.load(Ordering::SeqCst),
        0,
        "closing a source that holds no store opens nothing"
    );
    assert_eq!(s.pocket_token().await.unwrap(), "hf-secret");
    assert_eq!(opens.load(Ordering::SeqCst), 1);
    s.close();
    assert_eq!(s.pocket_token().await.unwrap(), "hf-secret");
    assert_eq!(s.pocket_token().await.unwrap(), "hf-secret");
    assert_eq!(
        opens.load(Ordering::SeqCst),
        2,
        "close, then the next call opens again and the store is kept"
    );
}

// @spec STORE-DLV-001, CTRL-RUNTIME-014
#[tokio::test]
async fn the_provisioner_over_the_store_writes_the_projections_and_derives_the_plan_from_the_same_read()
 {
    let w = world(
        json!({"vision": {"enabled": true, "model": "v", "obs": {}}, "stack": {"gpu": "on"}}),
        SECRETS,
    );
    struct NoDocker;
    impl cohost_control::provision::DockerRun for NoDocker {
        async fn run(
            &self,
            _: &[String],
            _: cohost_control::provision::DockerRunOpts,
        ) -> Result<cohost_control::exec::ExecOutput, cohost_control::exec::ExecError> {
            Ok(Default::default())
        }
    }
    let p = ComposeProvisioner::new(ProvisionerOptions {
        root: w.root.clone(),
        docker: NoDocker,
        env: BTreeMap::new(),
        source: source(&w),
        manifest: None,
    });
    let r = p.before().await.unwrap();
    assert!(
        r.plan
            .derivation
            .iter()
            .any(|d| d.service == "eyes" && d.on)
    );
    assert_eq!(r.plan.stack.gpu, cohost_control::compose::Gpu::On);
    assert!(w.root.join("data/projections/eyes/settings.json").exists());
}

// @spec CTRL-RUNTIME-022
#[tokio::test]
async fn a_call_that_panicked_leaves_no_store_behind_and_the_next_call_opens_a_fresh_one() {
    let w = world(json!({}), SECRETS);
    let opens = Arc::new(AtomicUsize::new(0));
    let (data, key, n) = (w.data.clone(), w.key.clone(), opens.clone());
    let s = StoreSource::new(
        w.root.clone(),
        Arc::new(move || {
            n.fetch_add(1, Ordering::SeqCst);
            options(&data, &key)
        }),
    );
    assert_eq!(s.pocket_token().await.unwrap(), "hf-secret");
    let e = s
        .with_store(|_| -> Result<(), cohost_store::error::StoreError> {
            panic!("a bug inside a store call")
        })
        .await
        .unwrap_err();
    assert!(e.contains("did not finish"), "{e}");
    assert_eq!(
        s.pocket_token().await.unwrap(),
        "hf-secret",
        "the next call works"
    );
    assert_eq!(
        opens.load(Ordering::SeqCst),
        2,
        "the store that was open during the panic was not reused"
    );
}

// @spec CTRL-RUNTIME-022
#[tokio::test]
async fn after_a_call_that_panicked_the_store_is_reopened_once_and_then_kept_open() {
    let w = world(json!({}), SECRETS);
    let opens = Arc::new(AtomicUsize::new(0));
    let (data, key, n) = (w.data.clone(), w.key.clone(), opens.clone());
    let s = StoreSource::new(
        w.root.clone(),
        Arc::new(move || {
            n.fetch_add(1, Ordering::SeqCst);
            options(&data, &key)
        }),
    );
    assert_eq!(s.pocket_token().await.unwrap(), "hf-secret");
    s.with_store(|_| -> Result<(), cohost_store::error::StoreError> {
        panic!("a bug inside a store call")
    })
    .await
    .unwrap_err();
    for _ in 0..5 {
        assert_eq!(s.pocket_token().await.unwrap(), "hf-secret");
    }
    assert_eq!(
        opens.load(Ordering::SeqCst),
        2,
        "one open before the panic and one after it; the later calls reuse the reopened store"
    );
}
