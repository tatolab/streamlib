// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A track declared on one gateway and written by a send reaches a receive
//! asking another gateway for it, through a relay running in this process.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use _moq_native::moq_gateway::MoqGatewayThread;
use _moq_native::moq_gateway_relay_settings::MoqGatewayRelaySettings;
use _moq_native::moq_node_ipc::{MoqNodeIpc, MoqProjectServiceNames};
use _moq_native::moq_track_receive::{
    MoqReceivedTrackOutput, MoqTrackReceiveAsked, MoqTrackReceiveThread,
};
use _moq_native::moq_track_send::{
    MoqTrackDeclarationThread, MoqTrackDeclared, MoqTrackSendPublisher,
};

/// Every object arrives at the output's one fixed project time, so a re-based
/// stamp leads it by at most the receive's own bound.
const A_REBASED_STAMP_LEADS_THE_FIXED_ARRIVAL_BY_AT_MOST_NS: i64 = 100_000_000;

#[derive(Debug, Clone, PartialEq)]
struct ObjectWritten {
    payload: Vec<u8>,
    timestamp_ns: i64,
    starts_group: bool,
}

#[derive(Default)]
struct WhatTheReceiveWrote {
    objects: Vec<ObjectWritten>,
    packets_stream_facts: Vec<serde_json::Value>,
    given_up_groups: u64,
    values: WhatANodeShowed,
}

/// The last value a node showed by each name.
type WhatANodeShowed = std::collections::HashMap<String, f64>;

struct RecordedReceiveOutput(Arc<Mutex<WhatTheReceiveWrote>>);

impl MoqReceivedTrackOutput for RecordedReceiveOutput {
    fn write_object(&mut self, payload: &[u8], timestamp_ns: i64, starts_group: bool) -> bool {
        self.0.lock().unwrap().objects.push(ObjectWritten {
            payload: payload.to_vec(),
            timestamp_ns,
            starts_group,
        });
        true
    }

    fn declare_groups_given_up(&mut self, given_up_group_count: u64) {
        self.0.lock().unwrap().given_up_groups += given_up_group_count;
    }

    fn set_packets_stream_facts_read_from_the_remote_catalog_entry(
        &mut self,
        packets_stream_facts: &serde_json::Value,
    ) {
        self.0
            .lock()
            .unwrap()
            .packets_stream_facts
            .push(packets_stream_facts.clone());
    }

    fn show_a_value(&mut self, name: &str, value: f64) {
        self.0.lock().unwrap().values.insert(name.into(), value);
    }

    fn project_time_now_ns(&self) -> i64 {
        10_000_000_000
    }
}

/// A public relay on ephemeral IPv4 loopback ports: `moq_relay::test_relay`
/// with its own dial socket on IPv4 too, for a host with no IPv6.
async fn a_relay_on_loopback() -> anyhow::Result<(moq_relay::Relay, url::Url, String)> {
    let mut config = moq_relay::Config::default();
    config.drain_timeout = Duration::ZERO;
    config.listen.bind = Some("127.0.0.1:0".parse()?);
    config.listen.tls.generate = vec!["localhost".into()];
    config.connect.bind = Some("127.0.0.1:0".parse()?);
    config.web.http.listen = Some("127.0.0.1:0".parse()?);
    config.auth.public = vec![moq_auth::Pattern::all()];
    let relay = moq_relay::Relay::load(config).await?;
    let quic = relay.quic_addr()?;
    let http = relay
        .web_addrs()
        .http
        .ok_or_else(|| anyhow::anyhow!("the relay serves no HTTP"))?;
    Ok((relay, format!("https://{quic}/").parse()?, http.to_string()))
}

/// The fingerprint the relay at `http` serves at `/certificate.sha256`.
fn the_certificate_fingerprint_served_at(http: &str) -> String {
    use std::io::{Read, Write};
    let mut connection = std::net::TcpStream::connect(http).unwrap();
    write!(
        connection,
        "GET /certificate.sha256 HTTP/1.0\r\nHost: localhost\r\n\r\n"
    )
    .unwrap();
    let mut response = String::new();
    connection.read_to_string(&mut response).unwrap();
    response
        .split("\r\n\r\n")
        .nth(1)
        .expect("the response has a body")
        .trim()
        .to_string()
}

fn wait_until(what: &str, timeout: Duration, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + timeout;
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_track_written_by_a_send_reaches_a_receive_through_the_relay_in_group_order() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_test_writer()
        .try_init();
    let relay_runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let (relay, relay_url, relay_http) = relay_runtime
        .block_on(a_relay_on_loopback())
        .expect("a relay binds on loopback");
    relay_runtime.spawn(async move {
        let _ = relay.run().await;
    });
    let fingerprint = the_certificate_fingerprint_served_at(&relay_http);

    let domain_root = tempfile::Builder::new()
        .prefix("moq")
        .tempdir_in("/tmp")
        .unwrap();
    let ipc = MoqNodeIpc::open_under_the_domain_root(
        domain_root.path(),
        MoqProjectServiceNames::of_the_project("run", "studio"),
    )
    .expect("the iceoryx2 node opens");

    let gateway_showed = Arc::new(Mutex::new(WhatANodeShowed::default()));
    let a_gateway_publishing = |gateway_node: &str, broadcast: &str| {
        let showed = Arc::clone(&gateway_showed);
        let is_the_sending_one = gateway_node == "gateway";
        let mut settings_handed_over = Some(
            MoqGatewayRelaySettings::read_from(
                serde_json::json!({
                    "kind": "moq-relay",
                    "relay_url": relay_url.as_str(),
                    "certificate_fingerprint": fingerprint,
                    "broadcast": broadcast,
                })
                .as_object()
                .unwrap(),
            )
            .expect("the settings read"),
        );
        MoqGatewayThread::spawn(
            ipc.clone(),
            gateway_node.into(),
            Box::new(move || settings_handed_over.take()),
            Box::new(move |name, value| {
                if is_the_sending_one {
                    showed.lock().unwrap().insert(name.into(), value);
                }
            }),
        )
        .expect("the gateway starts")
    };
    let mut gateway = a_gateway_publishing("gateway", "studio");
    let mut receiving_gateway = a_gateway_publishing("receiving-gateway", "audience");
    let catalog_entry = serde_json::json!({"section": "json", "entry": {}});
    let mut declaration = MoqTrackDeclarationThread::spawn(
        ipc.clone(),
        MoqTrackDeclared {
            track_node: "telemetry".into(),
            gateway_node: "gateway".into(),
            track: "telemetry".into(),
            catalog_entry: Some(catalog_entry.clone()),
        },
    )
    .expect("the track is declared");
    let mut send = MoqTrackSendPublisher::open(ipc.clone(), "telemetry").expect("the send opens");

    let received = Arc::new(Mutex::new(WhatTheReceiveWrote::default()));
    let mut receive = MoqTrackReceiveThread::spawn(
        ipc.clone(),
        MoqTrackReceiveAsked {
            receive_node: "receive".into(),
            gateway_node: "receiving-gateway".into(),
            broadcast: "studio.hang".into(),
            track: "telemetry".into(),
            max_age: Duration::from_secs(2),
        },
        Box::new(RecordedReceiveOutput(Arc::clone(&received))),
    )
    .expect("the receive starts");

    let mut written_group_starts = 0u64;
    wait_until(
        "the first objects to arrive",
        Duration::from_secs(20),
        || {
            send.send_message(
                format!("record {written_group_starts}").as_bytes(),
                1_000_000_000 + i64::try_from(written_group_starts).unwrap() * 33_000_000,
                true,
                0,
            )
            .unwrap();
            written_group_starts += 1;
            received.lock().unwrap().objects.len() >= 3
        },
    );

    let received_by_the_node = Arc::clone(&received);
    let received = received.lock().unwrap();
    assert!(
        received.packets_stream_facts.is_empty(),
        "a json track's entry states no Packets facts: {:?}",
        received.packets_stream_facts
    );
    let indices: Vec<u64> = received
        .objects
        .iter()
        .map(|object| {
            assert!(object.starts_group);
            String::from_utf8(object.payload.clone())
                .unwrap()
                .trim_start_matches("record ")
                .parse()
                .unwrap()
        })
        .collect();
    assert!(
        indices.windows(2).all(|pair| pair[0] < pair[1]),
        "the objects arrive in group order: {indices:?}"
    );
    let spacing = received.objects[1].timestamp_ns - received.objects[0].timestamp_ns;
    let track_spacing = i64::try_from(indices[1] - indices[0]).unwrap() * 33_000_000;
    assert_eq!(
        spacing,
        track_spacing.min(A_REBASED_STAMP_LEADS_THE_FIXED_ARRIVAL_BY_AT_MOST_NS),
        "the track's spacing is kept, up to the lead a stamp may take over its arrival"
    );
    let objects_received = received.objects.len() as f64;
    drop(received);

    wait_until(
        "the gateway to show its connection",
        Duration::from_secs(20),
        || {
            let showed = gateway_showed.lock().unwrap();
            [
                "round trip time to the relay, ms",
                "packets sent to the relay",
            ]
            .iter()
            .all(|name| showed.get(*name).is_some_and(|value| *value > 0.0))
        },
    );
    assert!(receive.stop_and_join(Duration::from_secs(2)));
    let received = received_by_the_node.lock().unwrap();
    assert!(received.values["objects received"] >= objects_received);
    drop(received);
    assert!(declaration.stop_and_join(Duration::from_secs(2)));
    assert!(gateway.stop_and_join(Duration::from_secs(5)));
    assert_eq!(
        gateway_showed.lock().unwrap()["objects published, telemetry"],
        written_group_starts as f64
    );
    assert!(receiving_gateway.stop_and_join(Duration::from_secs(5)));
}

/// A relay on loopback, run on `relay_runtime`: its URL and its certificate's fingerprint.
fn a_relay_running_on(relay_runtime: &tokio::runtime::Runtime) -> (url::Url, String) {
    let (relay, relay_url, relay_http) = relay_runtime
        .block_on(a_relay_on_loopback())
        .expect("a relay binds on loopback");
    relay_runtime.spawn(async move {
        let _ = relay.run().await;
    });
    (
        relay_url,
        the_certificate_fingerprint_served_at(&relay_http),
    )
}

/// The gateway `gateway_node` publishing `broadcast` at the relay `relay`.
fn a_gateway_dialing(
    ipc: &MoqNodeIpc,
    gateway_node: &str,
    broadcast: &str,
    (relay_url, fingerprint): &(url::Url, String),
) -> MoqGatewayThread {
    let mut settings_handed_over = Some(
        MoqGatewayRelaySettings::read_from(
            serde_json::json!({
                "kind": "moq-relay",
                "relay_url": relay_url.as_str(),
                "certificate_fingerprint": fingerprint,
                "broadcast": broadcast,
            })
            .as_object()
            .unwrap(),
        )
        .expect("the settings read"),
    );
    MoqGatewayThread::spawn(
        ipc.clone(),
        gateway_node.into(),
        Box::new(move || settings_handed_over.take()),
        Box::new(|_, _| {}),
    )
    .expect("the gateway starts")
}

/// The receive node `receive` reading `track` of `studio.hang` through `receiving-gateway`.
fn a_receive_reading(
    ipc: &MoqNodeIpc,
    track: &str,
    received: &Arc<Mutex<WhatTheReceiveWrote>>,
) -> MoqTrackReceiveThread {
    MoqTrackReceiveThread::spawn(
        ipc.clone(),
        MoqTrackReceiveAsked {
            receive_node: "receive".into(),
            gateway_node: "receiving-gateway".into(),
            broadcast: "studio.hang".into(),
            track: track.into(),
            max_age: Duration::from_secs(2),
        },
        Box::new(RecordedReceiveOutput(Arc::clone(received))),
    )
    .expect("the receive starts")
}

/// The track node `telemetry` declaring `track` on `gateway` as JSON.
fn a_declaration_of(ipc: &MoqNodeIpc, track: &str) -> MoqTrackDeclarationThread {
    a_declaration_with_its_entry(
        ipc,
        track,
        Some(serde_json::json!({"section": "json", "entry": {}})),
    )
}

/// The track node `telemetry` declaring `track` on `gateway` with `catalog_entry`; with none,
/// the entry is the one the stream facts the send hands over build.
fn a_declaration_with_its_entry(
    ipc: &MoqNodeIpc,
    track: &str,
    catalog_entry: Option<serde_json::Value>,
) -> MoqTrackDeclarationThread {
    MoqTrackDeclarationThread::spawn(
        ipc.clone(),
        MoqTrackDeclared {
            track_node: "telemetry".into(),
            gateway_node: "gateway".into(),
            track: track.into(),
            catalog_entry,
        },
    )
    .expect("the track is declared")
}

/// Send `<label> <n>` group after group through `send` until three of them reach `received`.
fn send_until_three_labeled_arrive(
    send: &mut MoqTrackSendPublisher,
    received: &Arc<Mutex<WhatTheReceiveWrote>>,
    label: &str,
    sent: &mut i64,
) {
    wait_until(
        &format!("three `{label}` objects to arrive"),
        Duration::from_secs(30),
        || {
            send.send_message(
                format!("{label} {sent}").as_bytes(),
                1_000_000_000 + *sent * 33_000_000,
                true,
                0,
            )
            .unwrap();
            *sent += 1;
            received
                .lock()
                .unwrap()
                .objects
                .iter()
                .filter(|object| object.payload.starts_with(format!("{label} ").as_bytes()))
                .count()
                >= 3
        },
    );
}

#[test]
fn a_track_renamed_and_its_gateways_moved_to_another_relay_carry_the_send_on_unreopened() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_test_writer()
        .try_init();
    let relay_runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let first_relay = a_relay_running_on(&relay_runtime);
    let second_relay = a_relay_running_on(&relay_runtime);
    let domain_root = tempfile::Builder::new()
        .prefix("moq")
        .tempdir_in("/tmp")
        .unwrap();
    let ipc = MoqNodeIpc::open_under_the_domain_root(
        domain_root.path(),
        MoqProjectServiceNames::of_the_project("run", "studio-edited-live"),
    )
    .expect("the iceoryx2 node opens");

    let mut gateway = a_gateway_dialing(&ipc, "gateway", "studio", &first_relay);
    let mut receiving_gateway =
        a_gateway_dialing(&ipc, "receiving-gateway", "audience", &first_relay);
    let mut declaration = a_declaration_of(&ipc, "first");
    let mut send = MoqTrackSendPublisher::open(ipc.clone(), "telemetry").expect("the send opens");
    let received = Arc::new(Mutex::new(WhatTheReceiveWrote::default()));
    let mut receive = a_receive_reading(&ipc, "first", &received);
    let mut sent = 0;
    send_until_three_labeled_arrive(&mut send, &received, "first", &mut sent);

    // The track node and the receive each start a thread for the new name while the one before
    // still runs, as a computed value builds its next value; the new one takes their services.
    let mut renamed_declaration = a_declaration_of(&ipc, "second");
    let mut renamed_receive = a_receive_reading(&ipc, "second", &received);
    assert!(
        declaration.stop_and_join(Duration::ZERO),
        "the declaration before has ended"
    );
    assert!(
        receive.stop_and_join(Duration::ZERO),
        "the receive before has ended"
    );
    send_until_three_labeled_arrive(&mut send, &received, "second", &mut sent);

    let mut moved_gateway = a_gateway_dialing(&ipc, "gateway", "studio", &second_relay);
    let mut moved_receiving_gateway =
        a_gateway_dialing(&ipc, "receiving-gateway", "audience", &second_relay);
    assert!(
        gateway.stop_and_join(Duration::ZERO),
        "the gateway before has ended"
    );
    assert!(
        receiving_gateway.stop_and_join(Duration::ZERO),
        "the receiving gateway before has ended"
    );
    send_until_three_labeled_arrive(&mut send, &received, "moved", &mut sent);

    assert!(renamed_receive.stop_and_join(Duration::from_secs(2)));
    assert!(renamed_declaration.stop_and_join(Duration::from_secs(2)));
    assert!(moved_gateway.stop_and_join(Duration::from_secs(5)));
    assert!(moved_receiving_gateway.stop_and_join(Duration::from_secs(5)));
}

#[test]
fn a_track_renamed_keeps_the_entry_its_stream_facts_built_and_its_objects_wrapped() {
    let relay_runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let relay = a_relay_running_on(&relay_runtime);
    let domain_root = tempfile::Builder::new()
        .prefix("moq")
        .tempdir_in("/tmp")
        .unwrap();
    let ipc = MoqNodeIpc::open_under_the_domain_root(
        domain_root.path(),
        MoqProjectServiceNames::of_the_project("run", "studio-encoded-renamed"),
    )
    .expect("the iceoryx2 node opens");

    let mut gateway = a_gateway_dialing(&ipc, "gateway", "studio", &relay);
    let mut receiving_gateway = a_gateway_dialing(&ipc, "receiving-gateway", "audience", &relay);
    let mut declaration = a_declaration_with_its_entry(&ipc, "first", None);
    let mut send = MoqTrackSendPublisher::open(ipc.clone(), "telemetry").expect("the send opens");
    let stream_facts = serde_json::json!({
        "family": "packets", "rfc6381_codec": "avc1.64001f",
        "coded_width": 1280, "coded_height": 720,
    });
    let received = Arc::new(Mutex::new(WhatTheReceiveWrote::default()));
    let mut receive = a_receive_reading(&ipc, "first", &received);
    let mut sent = 0;
    wait_until(
        "the receive to read the entry the stream facts built",
        Duration::from_secs(30),
        || {
            send.send_the_upstream_stream_facts_when_they_changed(Some(stream_facts.clone()))
                .unwrap();
            send.send_message(
                format!("first {sent}").as_bytes(),
                1_000_000_000 + sent * 33_000_000,
                true,
                0,
            )
            .unwrap();
            sent += 1;
            !received.lock().unwrap().packets_stream_facts.is_empty()
        },
    );
    send_until_three_labeled_arrive(&mut send, &received, "first", &mut sent);
    let facts_read_for_the_first_name =
        std::mem::take(&mut received.lock().unwrap().packets_stream_facts);

    // From here the send hands the facts over no more: within a second it does not hand
    // unchanged ones over again, so the renamed track has the entry only if the gateway kept it.
    let mut renamed_declaration = a_declaration_with_its_entry(&ipc, "second", None);
    let mut renamed_receive = a_receive_reading(&ipc, "second", &received);
    assert!(declaration.stop_and_join(Duration::ZERO));
    assert!(receive.stop_and_join(Duration::ZERO));
    send_until_three_labeled_arrive(&mut send, &received, "second", &mut sent);
    assert_eq!(
        received.lock().unwrap().packets_stream_facts.first(),
        facts_read_for_the_first_name.first(),
        "the renamed track's entry is the one the stream facts built"
    );

    assert!(renamed_receive.stop_and_join(Duration::from_secs(2)));
    assert!(renamed_declaration.stop_and_join(Duration::from_secs(2)));
    assert!(gateway.stop_and_join(Duration::from_secs(5)));
    assert!(receiving_gateway.stop_and_join(Duration::from_secs(5)));
}
