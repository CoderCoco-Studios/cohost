//! The projection and credential delivery around every start (CTRL-RUNTIME-014, CTRL-RUNTIME-018, STORE-DLV-*). Ported from
//! `provision.test.ts`, with the settings store replaced by a fake credential source.
mod common;
use cohost_control::compose::StackRead;
use cohost_control::deliveries::{DeliveryRecord, deliveries_file, read_deliveries};
use cohost_control::exec::{ExecError, ExecOutput};
use cohost_control::provision::{
    CREDENTIALS_SCRIPT, ComposeProvisioner, ContainerStart, CredentialSource, DockerRun,
    DockerRunOpts, OneShot, POCKET_SCRIPT, Provisioner, ProvisionerOptions,
};
use common::config;
use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::sync::{Arc, Mutex};

const TOKEN: &str = "an-owner-chosen-control-token-long-enough";

#[derive(Clone)]
struct FakeSource {
    read: StackRead,
    messages: BTreeMap<String, String>,
    pocket: String,
    fail_project: Option<String>,
    projected: Arc<Mutex<usize>>,
}

fn source() -> FakeSource {
    let msg = |unit: &str, secret: &str| {
        format!("{{\"unit\":\"{unit}\",\"credentials\":{{\"llm.openai.api_key\":\"{secret}\"}}}}")
    };
    FakeSource {
        read: StackRead {
            config: config(""),
            credentials: vec![],
        },
        messages: BTreeMap::from([
            ("cortex".to_string(), msg("cortex", "sk-llm-secret")),
            ("salience".to_string(), msg("salience", "sk-llm-secret")),
            ("memory".to_string(), msg("memory", "sk-llm-secret")),
            (
                "voice".to_string(),
                "{\"unit\":\"voice\",\"credentials\":{\"voice.openai.api_key\":\"sk-voice-secret\"}}"
                    .to_string(),
            ),
        ]),
        pocket: "hf-secret".into(),
        fail_project: None,
        projected: Default::default(),
    }
}

impl CredentialSource for FakeSource {
    async fn project(&self) -> Result<StackRead, String> {
        *self.projected.lock().unwrap() += 1;
        match &self.fail_project {
            Some(e) => Err(e.clone()),
            None => Ok(self.read.clone()),
        }
    }
    async fn message(&self, unit: &str) -> Result<Option<String>, String> {
        Ok(self.messages.get(unit).cloned())
    }
    async fn pocket_token(&self) -> Result<String, String> {
        Ok(self.pocket.clone())
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Call {
    args: Vec<String>,
    input: Option<String>,
}

/// A docker stand-in: `compose ps -q` lists the containers of `state`, `inspect` prints their start lines, `exec -i` records the
/// delivery with its input (failing for a container in `fail_exec`), and `compose ps` fails when `ps_fails`.
#[derive(Clone, Default)]
struct FakeDocker {
    state: Arc<Mutex<Vec<ContainerStart>>>,
    calls: Arc<Mutex<Vec<Call>>>,
    fail_exec: Arc<Mutex<BTreeSet<String>>>,
    ps_fails: Arc<Mutex<Option<String>>>,
    inspect_fails: Arc<Mutex<bool>>,
}

impl FakeDocker {
    fn set(&self, v: Vec<ContainerStart>) {
        *self.state.lock().unwrap() = v;
    }
    fn deliveries(&self) -> Vec<Call> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|c| c.args[0] == "exec")
            .cloned()
            .collect()
    }
}

impl DockerRun for FakeDocker {
    fn run(
        &self,
        args: &[String],
        opts: DockerRunOpts,
    ) -> impl Future<Output = Result<ExecOutput, ExecError>> + Send {
        let this = self.clone();
        let args = args.to_vec();
        async move {
            this.calls.lock().unwrap().push(Call {
                args: args.clone(),
                input: opts.input.clone(),
            });
            let state = this.state.lock().unwrap().clone();
            let out = |s: String| {
                Ok(ExecOutput {
                    stdout: s,
                    stderr: String::new(),
                })
            };
            if args[0] == "compose" && args[1] == "ps" {
                if let Some(e) = this.ps_fails.lock().unwrap().clone() {
                    return Err(ExecError::new(e));
                }
                return out(state
                    .iter()
                    .map(|c| c.id.clone())
                    .collect::<Vec<_>>()
                    .join("\n"));
            }
            if args[0] == "inspect" {
                if *this.inspect_fails.lock().unwrap() {
                    return Err(ExecError::new("inspect broke\nsecond line"));
                }
                let ids = &args[3..];
                return out(state
                    .iter()
                    .filter(|c| ids.contains(&c.id))
                    .map(|c| {
                        format!(
                            "{} /{} {} {} {}",
                            c.id, c.name, c.service, c.started_at, c.running
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n"));
            }
            if args[0] == "exec" && this.fail_exec.lock().unwrap().contains(&args[2]) {
                return Err(ExecError {
                    code: Some(126),
                    ..ExecError::new("exit 126")
                });
            }
            out(String::new())
        }
    }
}

fn boxed(id: &str, service: &str, started: &str) -> ContainerStart {
    ContainerStart {
        id: format!("{id:0<12}"),
        name: format!("cohost-{service}-1"),
        service: service.into(),
        started_at: started.into(),
        running: true,
    }
}

struct W {
    root: tempfile::TempDir,
    docker: FakeDocker,
    source: FakeSource,
}

fn world() -> W {
    W {
        root: tempfile::tempdir().unwrap(),
        docker: FakeDocker::default(),
        source: source(),
    }
}

fn provisioner(w: &W, env: &[(&str, &str)]) -> ComposeProvisioner<FakeDocker, FakeSource> {
    ComposeProvisioner::new(ProvisionerOptions {
        data_dir: w.root.path().join("data"),
        docker: w.docker.clone(),
        env: env
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        source: w.source.clone(),
        manifest: None,
    })
}

// @spec STORE-PROJ-003, CTRL-RUNTIME-014, STORE-TOK-005
#[tokio::test]
async fn before_refuses_a_token_before_writing_anything() {
    let w = world();
    let r = provisioner(&w, &[("CONTROL_TOKEN", TOKEN)]).before().await;
    assert!(r.is_err());
    assert!(!r.err().unwrap().contains(TOKEN));
    assert_eq!(
        *w.source.projected.lock().unwrap(),
        0,
        "nothing was projected"
    );
    assert!(
        w.docker.calls.lock().unwrap().is_empty(),
        "no docker command"
    );
    // A .env file is read by nothing: only the process environment is checked.
    std::fs::write(
        w.root.path().join(".env"),
        format!("CONTROL_TOKEN={TOKEN}\n"),
    )
    .unwrap();
    assert!(provisioner(&w, &[]).before().await.is_ok());
    assert_eq!(*w.source.projected.lock().unwrap(), 1);
}

// @spec CTRL-RUNTIME-014, CTRL-STACK-025
#[tokio::test]
async fn before_derives_the_plan_from_the_same_read_that_wrote_the_projections() {
    let mut w = world();
    w.source.read = StackRead {
        config: config(
            "vision: { enabled: true, model: v, obs: {} }\nconnections: { discord: { enabled: true, guild_id: \"1\", voice_channel_id: \"2\" } }\nstack: { gpu: on }\n",
        ),
        credentials: vec!["connections.discord.token".into()],
    };
    let r = provisioner(&w, &[]).before().await.unwrap();
    let on: Vec<_> = r
        .plan
        .derivation
        .iter()
        .filter(|d| d.on)
        .map(|d| d.service)
        .collect();
    assert!(
        on.contains(&"eyes") && on.contains(&"connector-discord"),
        "{on:?}"
    );
    assert_eq!(r.plan.stack.gpu, cohost_control::compose::Gpu::On);
    assert!(!format!("{:?}", r.plan).contains("bot-secret"));
}

// @spec STORE-PROJ-003
#[tokio::test]
async fn a_projection_that_cannot_be_written_fails_before_naming_the_reason() {
    let mut w = world();
    w.source.fail_project =
        Some("cannot write data/projections/cortex/settings.json (EACCES)\nmore".into());
    let e = provisioner(&w, &[]).before().await.err().unwrap();
    assert_eq!(
        e,
        "the projections could not be written: cannot write data/projections/cortex/settings.json (EACCES)"
    );
    assert!(
        w.docker.calls.lock().unwrap().is_empty(),
        "no docker command ran"
    );
}

// @spec STORE-DLV-001, STORE-DLV-003, STORE-DLV-006, CTRL-RUNTIME-018, STORE-DLV-008
#[tokio::test]
async fn after_delivers_to_every_container_the_command_started_never_to_an_untouched_one() {
    let w = world();
    w.docker.set(vec![
        boxed("a1", "cortex", "t1"),
        boxed("b1", "voice", "t1"),
        boxed("c1", "mouth", "t1"),
    ]);
    let p = provisioner(&w, &[]);
    let before = p.before().await.unwrap();
    // cortex restarted, voice untouched, salience and tts-pocket new, mouth restarted (it gets no message).
    w.docker.set(vec![
        boxed("a1", "cortex", "t2"),
        boxed("b1", "voice", "t1"),
        boxed("c1", "mouth", "t2"),
        boxed("d1", "salience", "t2"),
        boxed("e1", "tts-pocket", "t2"),
    ]);
    assert_eq!(before.after(None).await.detail, None);
    let delivered = w.docker.deliveries();
    let mut ids: Vec<_> = delivered.iter().map(|c| c.args[2].clone()).collect();
    ids.sort();
    assert_eq!(ids, ["a10000000000", "d10000000000", "e10000000000"]);
    let by = |id: &str| {
        delivered
            .iter()
            .find(|c| c.args[2] == format!("{id:0<12}"))
            .unwrap()
            .clone()
    };
    assert_eq!(
        by("a1").args[..5],
        ["exec", "-i", "a10000000000", "sh", "-c"].map(String::from)
    );
    assert_eq!(by("a1").args[5], CREDENTIALS_SCRIPT);
    assert_eq!(
        CREDENTIALS_SCRIPT,
        "umask 077 && cat > /run/cohost/.credentials.json.tmp && mv /run/cohost/.credentials.json.tmp /run/cohost/credentials.json"
    );
    let message: serde_json::Value =
        serde_json::from_str(by("a1").input.as_ref().unwrap()).unwrap();
    assert_eq!(message["unit"], "cortex");
    assert_eq!(
        message["credentials"]["llm.openai.api_key"],
        "sk-llm-secret"
    );
    assert_eq!(by("e1").args[5], POCKET_SCRIPT);
    assert_eq!(by("e1").input.as_deref(), Some("hf-secret"));
    for c in w.docker.calls.lock().unwrap().iter() {
        assert!(
            !c.args
                .iter()
                .any(|a| a.contains("sk-llm-secret") || a.contains("hf-secret")),
            "a credential is never an argument"
        );
    }
    let records = read_deliveries(&w.root.path().join("data"));
    assert_eq!(
        records["cortex"],
        DeliveryRecord {
            unit: "cortex".into(),
            container: "a10000000000".into(),
            started_at: "t2".into()
        }
    );
    assert_eq!(
        records["tts-pocket"],
        DeliveryRecord {
            unit: "tts-pocket".into(),
            container: "e10000000000".into(),
            started_at: "t2".into()
        }
    );
    assert!(!records.contains_key("voice"));
    let text = std::fs::read_to_string(deliveries_file(&w.root.path().join("data"))).unwrap();
    assert!(!text.contains("secret"));
}

// @spec STORE-DLV-006
#[tokio::test]
async fn the_pocket_server_always_gets_its_token_file_empty_when_the_store_holds_none() {
    let mut w = world();
    w.source.pocket = String::new();
    w.docker.set(vec![]);
    let before = provisioner(&w, &[]).before().await.unwrap();
    w.docker.set(vec![boxed("e1", "tts-pocket", "t1")]);
    assert!(before.after(None).await.ok);
    let d = w.docker.deliveries();
    assert_eq!(d.len(), 1);
    assert_eq!(d[0].args[5], POCKET_SCRIPT);
    assert_eq!(d[0].input.as_deref(), Some(""));
}

// @spec STORE-DLV-003, CTRL-RUNTIME-010
#[tokio::test]
async fn a_one_shot_gets_the_memory_message_by_its_name_and_a_failed_exec_names_the_unit_and_status()
 {
    let w = world();
    w.docker
        .fail_exec
        .lock()
        .unwrap()
        .insert("d20000000000".into());
    let p = provisioner(&w, &[]);
    let before = p.before().await.unwrap();
    assert!(
        before
            .after(Some(OneShot {
                name: "cohost-consolidate-x".into(),
                unit: "memory".into()
            }))
            .await
            .ok
    );
    let one = &w.docker.deliveries()[0];
    assert_eq!(one.args[2], "cohost-consolidate-x");
    let m: serde_json::Value = serde_json::from_str(one.input.as_ref().unwrap()).unwrap();
    assert_eq!(m["unit"], "memory");

    let again = p.before().await.unwrap();
    w.docker.set(vec![boxed("d2", "salience", "t9")]);
    let r = again.after(None).await;
    assert!(!r.ok);
    let d = r.detail.unwrap();
    assert!(
        d.contains("the credentials of salience could not be delivered (docker exec exited 126)"),
        "{d}"
    );
    assert!(!d.contains("sk-llm-secret"));
}

// @spec STORE-DLV-005
#[tokio::test]
async fn redeliver_goes_to_a_waiting_unit_and_one_whose_start_differs_from_its_record_and_skips_a_ready_unit_with_no_record()
 {
    let w = world();
    w.docker.set(vec![
        boxed("a3", "cortex", "t1"),
        boxed("b3", "voice", "t5"),
        boxed("c3", "salience", "t1"),
        boxed("e3", "tts-pocket", "t1"),
        boxed("f3", "mouth", "t1"),
    ]);
    let p = provisioner(&w, &[]);
    assert!(read_deliveries(&w.root.path().join("data")).is_empty());
    // voice was delivered at t4 and restarted by Docker since; salience is ready with no record; cortex waits.
    let seeded = BTreeMap::from([(
        "voice".to_string(),
        DeliveryRecord {
            unit: "voice".into(),
            container: "b30000000000".into(),
            started_at: "t4".into(),
        },
    )]);
    cohost_control::deliveries::write_deliveries(&w.root.path().join("data"), &seeded).unwrap();
    let waiting: BTreeSet<String> = ["cortex".to_string()].into();
    let ready: BTreeSet<String> = ["salience".to_string(), "voice".to_string()].into();
    let r = p.redeliver(&waiting, &ready).await;
    assert!(r.failures.is_empty(), "{:?}", r.failures);
    let mut delivered = r.delivered.clone();
    delivered.sort();
    assert_eq!(delivered, ["cortex", "tts-pocket", "voice"]);
    let records = read_deliveries(&w.root.path().join("data"));
    assert_eq!(
        records["voice"].started_at, "t5",
        "the stale record moves to the container's start"
    );
    assert_eq!(records["cortex"].started_at, "t1");
    let second = p
        .redeliver(
            &BTreeSet::new(),
            &[
                "salience".to_string(),
                "voice".to_string(),
                "cortex".to_string(),
            ]
            .into(),
        )
        .await;
    assert!(
        second.delivered.is_empty(),
        "at most once per container start"
    );
}

// @spec STORE-DLV-003
#[tokio::test]
async fn after_delivers_to_a_container_docker_restarted_since_its_recorded_delivery() {
    let w = world();
    w.docker.set(vec![boxed("aaa", "cortex", "t1")]);
    let p = provisioner(&w, &[]);
    let first = p.before().await.unwrap();
    w.docker.set(vec![boxed("aaa", "cortex", "t2")]);
    assert!(first.after(None).await.ok);
    assert_eq!(
        w.docker.deliveries().len(),
        1,
        "started by the command: delivered"
    );
    // Docker restarts it by its policy: a later command that leaves it untouched still delivers, because the record is stale.
    w.docker.set(vec![boxed("aaa", "cortex", "t3")]);
    let second = p.before().await.unwrap();
    assert!(second.after(None).await.ok);
    assert_eq!(
        w.docker.deliveries().len(),
        2,
        "StartedAt differs from the record: delivered again"
    );
    let third = p.before().await.unwrap();
    assert!(third.after(None).await.ok);
    assert_eq!(
        w.docker.deliveries().len(),
        2,
        "record current and not started: nothing delivered"
    );
    assert_eq!(
        read_deliveries(&w.root.path().join("data"))["cortex"].started_at,
        "t3"
    );
}

// @spec STORE-DLV-003
#[tokio::test]
async fn before_fails_delivering_nothing_when_the_projects_containers_cannot_be_listed() {
    let w = world();
    *w.docker.ps_fails.lock().unwrap() = Some("Cannot connect to the Docker daemon".into());
    let e = provisioner(&w, &[]).before().await.err().unwrap();
    assert!(
        e.contains("docker compose ps failed: Cannot connect to the Docker daemon"),
        "{e}"
    );
    assert!(
        e.ends_with(
            "nothing was started, so no credentials would be delivered to the wrong container"
        ),
        "{e}"
    );
    assert!(w.docker.deliveries().is_empty());
}

// @spec STORE-DLV-003
#[tokio::test]
async fn an_inspect_that_fails_is_named_and_stops_the_start() {
    let w = world();
    w.docker.set(vec![boxed("a1", "cortex", "t1")]);
    *w.docker.inspect_fails.lock().unwrap() = true;
    let e = provisioner(&w, &[]).before().await.err().unwrap();
    assert!(
        e.starts_with(
            "cannot read the containers' start times (docker inspect failed: inspect broke)"
        ),
        "{e}"
    );
}

// @spec STORE-DLV-003
#[tokio::test]
async fn containers_after_a_start_that_cannot_be_listed_say_the_app_delivers_and_name_no_command() {
    let w = world();
    let before = provisioner(&w, &[]).before().await.unwrap();
    *w.docker.ps_fails.lock().unwrap() = Some("daemon gone".into());
    let r = before.after(None).await;
    assert!(!r.ok);
    let detail = r.detail.unwrap();
    assert!(detail.contains(
        "the started units were not delivered to: the app delivers to them while it runs"
    ));
    assert!(!detail.contains("mise run"));
}

// @spec STORE-DLV-001
#[tokio::test]
async fn only_container_ids_reach_the_inspect_argv() {
    let w = world();
    w.docker.set(vec![boxed("a1", "cortex", "t1")]);
    provisioner(&w, &[]).before().await.unwrap();
    let calls = w.docker.calls.lock().unwrap().clone();
    let inspect = calls.iter().find(|c| c.args[0] == "inspect").unwrap();
    assert_eq!(inspect.args[1..3], ["--format", "{{.Id}} {{.Name}} {{index .Config.Labels \"com.docker.compose.service\"}} {{.State.StartedAt}} {{.State.Running}}"].map(String::from));
    assert_eq!(inspect.args[3..], ["a10000000000".to_string()]);
}

fn _assert_provisioner_object_safe(p: &dyn Provisioner) {
    let _ = p;
}
