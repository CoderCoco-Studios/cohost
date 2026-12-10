//! The applied view and the avatar host: the view's record and its listeners, its lock, and the `renderer` save the host runs inside that
//! lock. Ported from `services/dashboard/test/applied-view.test.ts` (DASH-AV-AVR-023, -024, -027, -028, DASH-AV-MDL-037) with the
//! rules of the crate (DSRV-RTE-056, -077, -083, -084). Every folder is a temporary directory.
mod common;
use axum::body::Body;
use axum::response::Response;
use cohost_dashboard::applied::{Applied, AppliedModel, AppliedView};
use cohost_dashboard::avatar::{AvatarHost, AvatarModels};
use cohost_dashboard::config::{Committed, ConfigHost, Framing, Loadable, Outcome};
use cohost_dashboard::models::{ModelLimits, models_dir};
use cohost_dashboard::routes::Fail;
use common::logged;
use futures_util::FutureExt;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::Poll;

fn stored() -> Vec<Loadable> {
    vec![
        Loadable {
            name: "Aiko.vrm".into(),
            version: "10-18c0a".into(),
        },
        Loadable {
            name: "Bea.vrm".into(),
            version: "20-18c0b".into(),
        },
    ]
}

fn framing(model: &str, zoom: f64, offset_y: f64, turn: f64) -> Framing {
    Framing {
        model: model.into(),
        zoom,
        offset_y,
        turn,
    }
}

fn applied(
    name: &str,
    version: &str,
    configured: &str,
    zoom: f64,
    offset_y: f64,
    turn: f64,
) -> Applied {
    Applied {
        model: Some(AppliedModel {
            name: name.into(),
            version: version.into(),
        }),
        configured_model: configured.into(),
        zoom,
        offset_y,
        turn,
    }
}

/// Polls a future once and gives it back: whether it is ready after one poll, which with a held lock is deterministic.
async fn poll_once<F: Future + Unpin>(f: &mut F) -> bool {
    std::future::poll_fn(|cx| Poll::Ready(Pin::new(&mut *f).poll(cx).is_ready())).await
}

// ------------------------------------------------------------------------------------------------------------------ the view

// @spec DASH-AV-AVR-023
#[test]
fn at_start_the_framing_is_the_renderers_and_the_model_is_the_loadable_stored_one_the_name_compares_equal_to()
 {
    let v = AppliedView::new();
    v.start(&framing("aiko.vrm", 1.5, -0.25, 30.0), &stored());
    assert_eq!(
        v.get(),
        applied("Aiko.vrm", "10-18c0a", "aiko.vrm", 1.5, -0.25, 30.0)
    );
}

// @spec DASH-AV-AVR-023
#[test]
fn at_start_an_empty_model_applies_none_and_a_name_that_does_not_load_applies_none_keeps_the_configured_name_and_warns()
 {
    let tmp = tempfile::tempdir().unwrap();
    let (dispatch, out) = logged(tmp.path());
    let v = AppliedView::new();
    tracing::dispatcher::with_default(&dispatch, || {
        v.start(&framing("", 2.0, 0.0, 0.0), &stored());
        assert_eq!((v.get().model, v.get().zoom), (None, 2.0));
        assert!(out.entries().is_empty(), "no warning for an empty model");
        v.start(&framing("Ghost.vrm", 1.0, 0.0, 0.0), &stored());
    });
    let a = v.get();
    assert_eq!((a.model, a.configured_model.as_str()), (None, "Ghost.vrm"));
    let log = out.entries();
    assert_eq!(log.len(), 1, "{log:?}");
    assert_eq!(log[0]["level"], 40, "a warning");
    assert_eq!(
        log[0]["msg"],
        "renderer.model names no stored model that loads: the renderer shows no model"
    );
    assert_eq!(
        (log[0]["key"].as_str(), log[0]["model"].as_str()),
        (Some("renderer.model"), Some("Ghost.vrm"))
    );
}

// @spec DASH-AV-AVR-024
#[test]
fn a_saved_renderer_section_sets_the_framing_and_the_model_and_a_blank_model_applies_none() {
    let v = AppliedView::new();
    v.start(&framing("Aiko.vrm", 1.0, 0.0, 0.0), &stored());
    v.apply(&framing("BEA.vrm", 2.5, 0.5, -45.0), &stored());
    assert_eq!(
        v.get(),
        applied("Bea.vrm", "20-18c0b", "BEA.vrm", 2.5, 0.5, -45.0)
    );
    v.apply(&framing("", 3.0, 0.0, 0.0), &stored());
    assert_eq!((v.get().model, v.get().zoom), (None, 3.0));
    // `apply` warns of nothing: a save has been checked against the models, `start` is the one that logs.
    v.apply(&framing("Ghost.vrm", 3.0, 0.0, 0.0), &stored());
    assert_eq!(v.get().model, None);
}

// @spec DASH-AV-AVR-027
#[test]
fn an_upload_that_replaces_the_applied_file_gives_the_applied_model_its_new_version() {
    let v = AppliedView::new();
    v.start(&framing("Aiko.vrm", 1.0, 0.0, 0.0), &stored());
    v.refresh(&[
        Loadable {
            name: "Aiko.vrm".into(),
            version: "99-18c0z".into(),
        },
        stored()[1].clone(),
    ]);
    assert_eq!(v.get().model.unwrap().version, "99-18c0z");
    v.refresh(&stored()[1..]);
    assert_eq!(
        v.get().model.unwrap().version,
        "99-18c0z",
        "no stored file to follow: the view keeps its last version"
    );
    let none = AppliedView::new();
    none.refresh(&stored());
    assert_eq!(
        none.get().model,
        None,
        "no applied model: nothing to follow"
    );
}

// @spec DASH-AV-AVR-024
#[test]
fn the_view_calls_its_listeners_after_each_change_and_a_stopped_listener_gets_nothing_more() {
    let v = AppliedView::new();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s = seen.clone();
    let id = v.on_change(move |a| s.lock().unwrap().push(a.zoom));
    v.apply(&framing("", 2.0, 0.0, 0.0), &stored());
    v.off(id);
    v.apply(&framing("", 3.0, 0.0, 0.0), &stored());
    assert_eq!(*seen.lock().unwrap(), [2.0]);
}

// @spec DASH-AV-AVR-021, DASH-AV-AVR-027
#[test]
fn a_refresh_that_changes_nothing_calls_no_listener_and_an_apply_calls_them_whether_or_not_it_changed_anything()
 {
    let v = AppliedView::new();
    let calls = Arc::new(AtomicUsize::new(0));
    let c = calls.clone();
    v.on_change(move |_| {
        c.fetch_add(1, Ordering::SeqCst);
    });
    let none = AppliedView::new();
    let c = calls.clone();
    none.on_change(move |_| {
        c.fetch_add(100, Ordering::SeqCst);
    });
    none.refresh(&stored());
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "no applied model: nothing to follow"
    );
    v.start(&framing("Aiko.vrm", 1.0, 0.0, 0.0), &stored());
    assert_eq!(calls.load(Ordering::SeqCst), 1, "a start sets the view");
    v.refresh(&stored());
    v.refresh(&stored()[1..]);
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "the same version, and no stored file to follow, change nothing"
    );
    let moved = vec![Loadable {
        name: "Aiko.vrm".into(),
        version: "99-18c0z".into(),
    }];
    v.refresh(&moved);
    assert_eq!(calls.load(Ordering::SeqCst), 2, "a new version is a change");
    v.refresh(&moved);
    assert_eq!(calls.load(Ordering::SeqCst), 2, "and then nothing is");
    // Node's `apply` sets the view whatever it held, so it pushes even a view equal to the one it had.
    v.apply(&framing("Aiko.vrm", 1.0, 0.0, 0.0), &moved);
    v.apply(&framing("Aiko.vrm", 1.0, 0.0, 0.0), &moved);
    assert_eq!(calls.load(Ordering::SeqCst), 4);
}

// @spec DSRV-RTE-086
#[test]
fn a_push_visits_the_listeners_as_a_live_set_does_one_removed_by_an_earlier_listener_is_skipped_and_one_added_is_visited()
 {
    let v = Arc::new(AppliedView::new());
    let log = Arc::new(Mutex::new(Vec::new()));
    let b_id = Arc::new(Mutex::new(None));
    let once = Arc::new(AtomicBool::new(false));
    let (view, l, b, o) = (v.clone(), log.clone(), b_id.clone(), once.clone());
    v.on_change(move |_| {
        l.lock().unwrap().push("A");
        if !o.swap(true, Ordering::SeqCst) {
            view.off(b.lock().unwrap().expect("B is registered"));
            let l = l.clone();
            view.on_change(move |_| l.lock().unwrap().push("C"));
        }
    });
    let l = log.clone();
    *b_id.lock().unwrap() = Some(v.on_change(move |_| l.lock().unwrap().push("B")));
    let l = log.clone();
    v.on_change(move |_| l.lock().unwrap().push("D"));
    v.apply(&framing("", 2.0, 0.0, 0.0), &stored());
    assert_eq!(
        *log.lock().unwrap(),
        ["A", "D", "C"],
        "B was removed before its turn, and C was added behind D during the push"
    );
    log.lock().unwrap().clear();
    v.apply(&framing("", 3.0, 0.0, 0.0), &stored());
    assert_eq!(
        *log.lock().unwrap(),
        ["A", "D", "C"],
        "the next push has no B"
    );
    // A listener that stops itself during its own call is not called again, and the others still are.
    let me = Arc::new(Mutex::new(None));
    let (view, l, m) = (v.clone(), log.clone(), me.clone());
    *me.lock().unwrap() = Some(v.on_change(move |_| {
        l.lock().unwrap().push("S");
        view.off(m.lock().unwrap().unwrap());
    }));
    log.lock().unwrap().clear();
    v.apply(&framing("", 4.0, 0.0, 0.0), &stored());
    v.apply(&framing("", 5.0, 0.0, 0.0), &stored());
    assert_eq!(*log.lock().unwrap(), ["A", "D", "C", "S", "A", "D", "C"]);
}

// @spec DASH-AV-AVR-021
#[test]
fn a_listener_that_panics_is_logged_and_skipped_the_change_is_kept_and_the_other_listeners_still_run()
 {
    let tmp = tempfile::tempdir().unwrap();
    let (dispatch, out) = logged(tmp.path());
    let v = AppliedView::new();
    let seen = Arc::new(Mutex::new(Vec::new()));
    v.on_change(|_| panic!("broken relay"));
    let s = seen.clone();
    v.on_change(move |a| s.lock().unwrap().push(a.zoom));
    tracing::dispatcher::with_default(&dispatch, || {
        v.apply(&framing("", 2.0, 0.0, 0.0), &stored());
        v.refresh(&stored());
    });
    assert_eq!(v.get().zoom, 2.0);
    assert_eq!(*seen.lock().unwrap(), [2.0]);
    let log = out.entries();
    assert_eq!(log.len(), 1, "{log:?}");
    assert_eq!(
        (log[0]["level"].as_i64(), log[0]["msg"].as_str()),
        (
            Some(40),
            Some("an applied-view listener failed; the change is kept")
        )
    );
    assert!(
        log[0]["err"].as_str().unwrap().contains("broken relay"),
        "{:?}",
        log[0]
    );
}

// @spec DSRV-RTE-083, DASH-AV-AVR-028
#[tokio::test]
async fn the_lock_gives_itself_in_the_order_it_was_asked_for_and_is_free_when_its_holder_panics() {
    let v = Arc::new(AppliedView::new());
    let held = v.lock().await;
    let mut first = Box::pin(v.lock());
    let mut second = Box::pin(v.lock());
    assert!(
        !poll_once(&mut first).await && !poll_once(&mut second).await,
        "both wait for the holder"
    );
    drop(held);
    assert!(
        !poll_once(&mut second).await,
        "the second asked later, so it waits for the first"
    );
    let guard = first.await;
    assert!(!poll_once(&mut second).await, "the first holds it");
    drop(guard);
    drop(second.await);
    let v2 = v.clone();
    let died = tokio::spawn(async move {
        let _g = v2.lock().await;
        panic!("a holder that dies");
    })
    .await;
    assert!(died.is_err());
    drop(v.lock().await);
}

// ------------------------------------------------------------------------------------------------------------------ the host

fn models_in(data: &std::path::Path) -> Arc<AvatarModels> {
    Arc::new(AvatarModels::new(data, ModelLimits::default()))
}

fn put_model(data: &std::path::Path, name: &str, bytes: &[u8]) {
    let dir = models_dir(data);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(name), bytes).unwrap();
}

fn glb(json: &str) -> Vec<u8> {
    let mut body = json.as_bytes().to_vec();
    while !body.len().is_multiple_of(4) {
        body.push(b' ');
    }
    let mut out = b"glTF".to_vec();
    out.extend(2u32.to_le_bytes());
    out.extend(((20 + body.len()) as u32).to_le_bytes());
    out.extend((body.len() as u32).to_le_bytes());
    out.extend(0x4e4f534au32.to_le_bytes());
    out.extend(body);
    out
}

const GOOD: &str =
    r#"{"extensionsUsed":["VRMC_vrm"],"extensions":{"VRMC_vrm":{"meta":{"name":"x"}}}}"#;

fn ok(framing: Option<Framing>) -> Result<Outcome, Fail> {
    Ok(Outcome {
        response: Response::new(Body::empty()),
        committed: Some(Committed { framing }),
    })
}

// @spec DSRV-RTE-056, DASH-AV-MDL-037
#[tokio::test]
async fn a_renderer_save_waits_for_the_applied_views_lock_and_lists_the_models_only_once_it_holds_it()
 {
    let data = tempfile::tempdir().unwrap();
    put_model(data.path(), "Hana.vrm", &glb(GOOD));
    let models = models_in(data.path());
    let host = AvatarHost::new(models.clone());
    let guard = models.applied.lock().await;
    let entered = Arc::new(AtomicBool::new(false));
    let listed = Arc::new(Mutex::new(Vec::new()));
    let (e, l) = (entered.clone(), listed.clone());
    let mut save = Box::pin(host.renderer_save(Box::new(move |m| {
        Box::pin(async move {
            e.store(true, Ordering::SeqCst);
            *l.lock().unwrap() = m;
            ok(None)
        })
    })));
    assert!(!poll_once(&mut save).await, "the save waits for the holder");
    assert!(!entered.load(Ordering::SeqCst), "and has run nothing");
    // A model that appears while the save waits is in the listing it makes after the lock: the listing is inside the lock.
    put_model(data.path(), "Later.vrm", &glb(GOOD));
    drop(guard);
    save.await.unwrap();
    assert!(entered.load(Ordering::SeqCst));
    let names: Vec<String> = listed
        .lock()
        .unwrap()
        .iter()
        .map(|m| m.name.clone())
        .collect();
    assert_eq!(names, ["Hana.vrm", "Later.vrm"]);
}

// @spec DSRV-RTE-056, DASH-AV-AVR-024
#[tokio::test]
async fn a_committed_renderer_save_sets_the_view_from_its_framing_before_the_lock_is_released_and_anything_else_does_not()
 {
    let data = tempfile::tempdir().unwrap();
    put_model(data.path(), "Hana.vrm", &glb(GOOD));
    put_model(
        data.path(),
        "Broken.vrm",
        b"not a model at all, but long enough to be read",
    );
    let models = models_in(data.path());
    let host = AvatarHost::new(models.clone());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s = seen.clone();
    let held_in_push = Arc::new(Mutex::new(Vec::new()));
    let (h, applied_view) = (held_in_push.clone(), models.applied.clone());
    models.applied.on_change(move |a| {
        // The lock is tried once, without waiting: a view that is pushed before the lock is released finds it taken.
        h.lock()
            .unwrap()
            .push(applied_view.lock().now_or_never().is_none());
        s.lock().unwrap().push(a.clone());
    });
    // Neither a refused save, nor a dry run, nor a save of a section with no framing sets the view.
    host.renderer_save(Box::new(|_| {
        Box::pin(async {
            Ok(Outcome {
                response: Response::new(Body::empty()),
                committed: None,
            })
        })
    }))
    .await
    .unwrap();
    host.renderer_save(Box::new(|_| Box::pin(async { ok(None) })))
        .await
        .unwrap();
    assert!(seen.lock().unwrap().is_empty());
    assert_eq!(models.applied.get().model, None);
    // A committed save does, with the models that load: the model that fails its head check is not one.
    let framing = framing("hANA.vrm", 1.5, 0.25, 10.0);
    host.renderer_save(Box::new({
        let framing = framing.clone();
        move |m| {
            Box::pin(async move {
                assert_eq!(m.len(), 1, "the broken model does not load");
                ok(Some(framing))
            })
        }
    }))
    .await
    .unwrap();
    let a = models.applied.get();
    assert_eq!(
        (
            a.model.as_ref().map(|m| m.name.as_str()),
            a.configured_model.as_str(),
            a.zoom,
            a.offset_y,
            a.turn
        ),
        (Some("Hana.vrm"), "hANA.vrm", 1.5, 0.25, 10.0)
    );
    assert_eq!(seen.lock().unwrap().len(), 1, "the view is pushed once");
    assert_eq!(
        *held_in_push.lock().unwrap(),
        [true],
        "the listener found the lock still held"
    );
    drop(models.applied.lock().await);
    // A save that fails ends with its failure and sets nothing.
    let r = host
        .renderer_save(Box::new(|_| {
            Box::pin(async { Err(Fail::Error("boom".into())) })
        }))
        .await;
    assert_eq!(r.unwrap_err(), Fail::Error("boom".into()));
    assert_eq!(seen.lock().unwrap().len(), 1);
}

// @spec DSRV-RTE-056
#[tokio::test]
async fn a_folder_that_cannot_be_listed_fails_the_save_before_it_runs_and_frees_the_lock() {
    let data = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(data.path().join("dashboard")).unwrap();
    std::fs::write(
        models_dir(data.path()),
        b"a file where the folder should be",
    )
    .unwrap();
    let models = models_in(data.path());
    let host = AvatarHost::new(models.clone());
    let ran = Arc::new(AtomicBool::new(false));
    let r = ran.clone();
    let out = host
        .renderer_save(Box::new(move |_| {
            Box::pin(async move {
                r.store(true, Ordering::SeqCst);
                ok(None)
            })
        }))
        .await;
    let Err(Fail::Error(text)) = out else {
        panic!("{:?}", out.map(|_| ()))
    };
    assert!(
        text.starts_with("Error: ENOTDIR: not a directory, scandir '"),
        "{text}"
    );
    assert!(!ran.load(Ordering::SeqCst));
    drop(models.applied.lock().await);
}

// ------------------------------------------------------------------------------------------------------------------ the folder and the start

// @spec DSRV-RTE-077
#[test]
fn the_folder_is_under_the_data_directory_the_store_was_given_and_nowhere_else() {
    let data = tempfile::tempdir().unwrap();
    let m = AvatarModels::new(data.path(), ModelLimits::default());
    assert_eq!(
        m.store.dir(),
        data.path().join("dashboard").join("avatar-models")
    );
    assert_eq!(
        models_dir(std::path::Path::new("/some/data")),
        std::path::Path::new("/some/data/dashboard/avatar-models")
    );
}

// @spec DSRV-RTE-084, DASH-AV-MDL-031, DASH-AV-AVR-023
#[tokio::test]
async fn the_start_sweeps_the_folder_lists_the_models_and_sets_the_view_from_the_stored_renderer_section()
 {
    let data = tempfile::tempdir().unwrap();
    put_model(data.path(), "Hana.vrm", &glb(GOOD));
    put_model(data.path(), ".incoming-0123456789abcdef", b"partial");
    let models = models_in(data.path());
    models
        .start(&framing("hana.vrm", 1.25, 0.5, 7.0))
        .await
        .unwrap();
    assert!(
        !models_dir(data.path())
            .join(".incoming-0123456789abcdef")
            .exists()
    );
    assert!(models_dir(data.path()).join("Hana.vrm").exists());
    let a = models.applied.get();
    assert_eq!(
        (
            a.model.as_ref().map(|m| m.name.as_str()),
            a.zoom,
            a.offset_y,
            a.turn
        ),
        (Some("Hana.vrm"), 1.25, 0.5, 7.0)
    );
    // No folder is made by a start.
    let empty = tempfile::tempdir().unwrap();
    let none = models_in(empty.path());
    none.start(&framing("", 1.0, 0.0, 0.0)).await.unwrap();
    assert!(!models_dir(empty.path()).exists());
}

// @spec DSRV-RTE-084
#[tokio::test]
async fn a_folder_the_start_cannot_read_fails_it() {
    let data = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(data.path().join("dashboard")).unwrap();
    std::fs::write(models_dir(data.path()), b"x").unwrap();
    let err = models_in(data.path())
        .start(&framing("", 1.0, 0.0, 0.0))
        .await
        .unwrap_err();
    assert!(matches!(err, Fail::Error(t) if t.contains("ENOTDIR")));
}
