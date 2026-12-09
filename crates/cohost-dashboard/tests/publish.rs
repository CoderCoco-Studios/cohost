//! Publishing an event to the events stream (DSRV-RTE-004).
mod common;
use cohost_bus::transport::EventStream;
use cohost_dashboard::events::{Json, Refusal};
use cohost_dashboard::publish::{PublishError, publish};
use common::fake_bus::FakeBus;

fn chat() -> Json {
    Json::parse(r#"{"platform":"twitch","user":"a","text":"hi","extra":1}"#).unwrap()
}

// @spec DSRV-RTE-004
#[tokio::test]
async fn a_publish_appends_the_entry_the_schema_builds_and_returns_the_id_the_stream_gave() {
    let bus = FakeBus::new();
    let id = publish(&*bus, "chat.message", chat(), 1_700_000_000_123)
        .await
        .unwrap();
    let appended = bus.appended();
    assert_eq!(appended.len(), 1);
    let (stream, fields) = &appended[0];
    assert_eq!(*stream, EventStream::Events);
    assert_eq!(id, "1-0");
    assert_eq!(fields.r#type, "chat.message");
    assert_eq!(fields.ts, "1700000000123");
    assert_eq!(fields.source, "dashboard");
    // The payload as the schema returns it: the unknown member is gone and the defaults are in.
    assert_eq!(
        fields.data,
        r#"{"platform":"twitch","user":"a","text":"hi","isMod":false,"isSub":false,"mentionsCohost":false}"#
    );
}

// @spec DSRV-RTE-004
#[tokio::test]
async fn a_payload_the_schema_refuses_and_a_type_it_does_not_hold_append_nothing() {
    let bus = FakeBus::new();
    let bad = Json::parse(r#"{"platform":"twitch"}"#).unwrap();
    assert!(matches!(
        publish(&*bus, "chat.message", bad, 1).await,
        Err(PublishError::Refused(Refusal::Invalid(_)))
    ));
    assert!(matches!(
        publish(&*bus, "no.such", chat(), 1).await,
        Err(PublishError::Refused(Refusal::UnknownType))
    ));
    assert!(matches!(
        publish(&*bus, "service.heartbeat", chat(), 1).await,
        Err(PublishError::Refused(Refusal::HealthStream))
    ));
    assert!(bus.appended().is_empty());
}

// @spec DSRV-RTE-004
#[tokio::test]
async fn a_failed_append_is_the_buss_error() {
    let bus = FakeBus::new();
    bus.set_fail_append(true);
    assert!(matches!(
        publish(&*bus, "chat.message", chat(), 1).await,
        Err(PublishError::Bus(_))
    ));
}
