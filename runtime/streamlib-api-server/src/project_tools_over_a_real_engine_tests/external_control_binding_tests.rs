// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! An input of a running project follows the OSC fader the project binds it to, at no cost to the
//! graph, until the binding is removed.

use std::time::Instant;

use streamlib::sdk::runtime::graph_renders_and_commits_counted_for_a_test::commits_begun_of;
use tokio::net::UdpSocket;

use super::input_value_set_tests::{
    MIXER_NODE_UUID, a_project_whose_main_comp_holds_a_mixer, the_input_named,
};
use super::*;
use crate::control_json_rpc_adapter::tests::ControlServedWithAnMcpClient;

const FOLLOWS_WITHIN: Duration = Duration::from_secs(10);

/// One OSC message of one float from a loopback port to `port`.
struct OscSender {
    socket: UdpSocket,
    port: u16,
}

impl OscSender {
    async fn to(port: u16) -> Self {
        Self {
            socket: UdpSocket::bind("127.0.0.1:0")
                .await
                .expect("a loopback port binds"),
            port,
        }
    }

    async fn send(&self, address: &str, sent: f32) {
        let padded = |text: &str| {
            let mut bytes = text.as_bytes().to_vec();
            bytes.resize((bytes.len() / 4 + 1) * 4, 0);
            bytes
        };
        let mut packet = padded(address);
        packet.extend(padded(",f"));
        packet.extend(sent.to_be_bytes());
        self.socket
            .send_to(&packet, ("127.0.0.1", self.port))
            .await
            .expect("a loopback datagram is sent");
    }
}

/// Listen for OSC on a free port.
async fn osc_turned_on(served: &ControlServedWithAnMcpClient) -> OscSender {
    let port = UdpSocket::bind("127.0.0.1:0")
        .await
        .expect("a loopback port binds")
        .local_addr()
        .expect("a bound port has an address")
        .port();
    let answered = served
        .control_call(
            "set_osc_listening",
            json!({ "listening": true, "port": port }),
        )
        .await;
    assert_eq!(answered["result"]["osc"]["listening"], true, "{answered}");
    OscSender::to(port).await
}

/// Bind the OSC address `address` to the input `input` of `node`, answering what was saved.
async fn bound(
    served: &ControlServedWithAnMcpClient,
    project: &ProjectWithGraphDocuments,
    address: &str,
    (node, input): (&str, &str),
    how: Value,
) -> Value {
    let control = json!({ "kind": "osc", "address": address, "argument": 0 });
    bound_to(served, project, control, (node, input), how).await
}

/// Bind `control` to the input `input` of `node`, answering what was saved.
async fn bound_to(
    served: &ControlServedWithAnMcpClient,
    project: &ProjectWithGraphDocuments,
    control: Value,
    (node, input): (&str, &str),
    how: Value,
) -> Value {
    let mut request = json!({
        "project_directory": project.path(),
        "control": control,
        "target": { "kind": "input", "node": node, "input": input },
    });
    request
        .as_object_mut()
        .expect("the request is an object")
        .extend(how.as_object().cloned().unwrap_or_default());
    let answered = served
        .control_call("set_external_control_binding", request)
        .await;
    assert!(answered["error"].is_null(), "{answered}");
    answered["result"]["binding"].clone()
}

async fn the_bindings_listed(
    served: &ControlServedWithAnMcpClient,
    project: &ProjectWithGraphDocuments,
) -> Vec<Value> {
    let answered = served
        .control_call(
            "list_external_controls",
            json!({ "project_directory": project.path() }),
        )
        .await;
    answered["result"]["bindings"]
        .as_array()
        .cloned()
        .unwrap_or_else(|| panic!("{answered}"))
}

impl AnEngineRecordingItsProjectsInATemporaryStateDirectory {
    async fn the_mixer_reads(&self, project_id: &str, input: &str, value: Value) {
        let deadline = Instant::now() + FOLLOWS_WITHIN;
        loop {
            let read = the_input_named(
                &the_node_named(&self.the_live_graph_of(project_id), "mixer"),
                input,
            );
            if read["value"] == value {
                assert_eq!(read["value_comes_from"], "live", "{read}");
                return;
            }
            assert!(
                Instant::now() < deadline,
                "`{input}` reads {read}, not {value}"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_input_follows_the_osc_fader_bound_to_it_until_the_binding_is_removed() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = a_project_whose_main_comp_holds_a_mixer();
    let (project_id, served) = engine
        .the_comp_main_of_the_project_started_and_served(&project)
        .await;
    let osc = osc_turned_on(&served).await;
    let gain = bound(
        &served,
        &project,
        "/fader",
        (MIXER_NODE_UUID, "gain"),
        json!({ "behavior": "follow", "low": 0.0, "high": 4.0 }),
    )
    .await;
    bound(
        &served,
        &project,
        "/pad",
        (MIXER_NODE_UUID, "frame_width"),
        json!({ "behavior": "hold", "low": 640, "high": 1920 }),
    )
    .await;
    for listed in the_bindings_listed(&served, &project).await {
        assert_eq!(listed["control_is_heard"], true, "{listed}");
        assert!(
            listed["input_does_not_follow_because"].is_null(),
            "{listed}"
        );
    }
    let loaded_project = engine
        .operations_on_the_loaded_projects()
        .loaded_project_identity_of_the_project_a_call_names(&project_id)
        .expect("the project is loaded");
    let commits_begun_before = commits_begun_of(&loaded_project);

    for step in 0_u8..=200 {
        osc.send("/fader", f32::from(step) / 400.0).await;
    }
    engine
        .the_mixer_reads(&project_id, "gain", json!(2.0))
        .await;
    osc.send("/pad", 1.0).await;
    engine
        .the_mixer_reads(&project_id, "frame_width", json!(1920))
        .await;
    osc.send("/pad", 0.0).await;
    engine
        .the_mixer_reads(&project_id, "frame_width", json!(640))
        .await;
    assert_eq!(
        commits_begun_of(&loaded_project),
        commits_begun_before,
        "a move of a control began a commit"
    );

    let removed = served
        .control_call(
            "remove_external_control_binding",
            json!({ "project_directory": project.path(), "binding": gain["binding"] }),
        )
        .await;
    assert!(removed["error"].is_null(), "{removed}");
    assert_eq!(the_bindings_listed(&served, &project).await.len(), 1);
    osc.send("/fader", 0.0).await;
    osc.send("/pad", 1.0).await;
    engine
        .the_mixer_reads(&project_id, "frame_width", json!(1920))
        .await;
    engine
        .the_mixer_reads(&project_id, "gain", json!(2.0))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_binding_says_why_its_input_does_not_follow_and_is_refused_when_it_does_not_read() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = a_project_whose_main_comp_holds_a_mixer();
    let (_, served) = engine
        .the_comp_main_of_the_project_started_and_served(&project)
        .await;
    let follow = json!({ "behavior": "follow" });
    for (node, input, why) in [
        (MIXER_NODE_UUID, "pitch", "`mixer` has no input `pitch`"),
        (
            "00000000-0000-4000-8000-000000000001",
            "gain",
            "the project has no node 00000000-0000-4000-8000-000000000001",
        ),
    ] {
        let saved = bound(&served, &project, "/fader", (node, input), follow.clone()).await;
        let listed = the_bindings_listed(&served, &project)
            .await
            .into_iter()
            .find(|listed| listed["binding"] == saved["binding"])
            .expect("the binding is listed");
        assert_eq!(listed["input_does_not_follow_because"], why, "{listed}");
        assert_eq!(listed["control_is_heard"], false, "OSC is off");
    }

    let refused = served
        .control_call(
            "set_external_control_binding",
            json!({
                "project_directory": project.path(),
                "control": { "kind": "osc", "address": "fader", "argument": 0 },
                "target": { "kind": "input", "node": MIXER_NODE_UUID, "input": "gain" },
                "behavior": "follow",
            }),
        )
        .await;
    assert!(
        refused["error"]["message"]
            .as_str()
            .is_some_and(|words| words.contains("begins with `/`")),
        "{refused}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pad_whose_binding_is_changed_while_it_is_held_moves_the_input_as_it_says_now() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = a_project_whose_main_comp_holds_a_mixer();
    let (project_id, served) = engine
        .the_comp_main_of_the_project_started_and_served(&project)
        .await;
    let osc = osc_turned_on(&served).await;
    let width = (MIXER_NODE_UUID, "frame_width");
    let hold = json!({ "behavior": "hold", "low": 640, "high": 1920 });
    let saved = bound(&served, &project, "/pad", width, hold).await;
    osc.send("/pad", 1.0).await;
    engine
        .the_mixer_reads(&project_id, "frame_width", json!(1920))
        .await;

    let narrower = json!({
        "binding": saved["binding"], "behavior": "hold", "low": 320, "high": 1280,
    });
    bound(&served, &project, "/pad", width, narrower).await;
    assert_eq!(the_bindings_listed(&served, &project).await.len(), 1);
    osc.send("/pad", 0.0).await;
    osc.send("/pad", 1.0).await;
    engine
        .the_mixer_reads(&project_id, "frame_width", json!(1280))
        .await;
    osc.send("/pad", 0.0).await;
    engine
        .the_mixer_reads(&project_id, "frame_width", json!(320))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_and_an_event_reported_move_the_inputs_of_the_project_they_name() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = a_project_whose_main_comp_holds_a_mixer();
    let (project_id, served) = engine
        .the_comp_main_of_the_project_started_and_served(&project)
        .await;
    bound_to(
        &served,
        &project,
        json!({ "kind": "key", "code": "KeyW" }),
        (MIXER_NODE_UUID, "frame_width"),
        json!({ "behavior": "hold", "low": 640, "high": 1920 }),
    )
    .await;
    bound_to(
        &served,
        &project,
        json!({ "kind": "event", "name": "goal" }),
        (MIXER_NODE_UUID, "gain"),
        json!({ "behavior": "follow", "low": 0.0, "high": 4.0 }),
    )
    .await;

    let report = async |project_id: &str, control: Value, position: f64| {
        served
            .control_call(
                "report_external_control_move",
                json!({ "project_id": project_id, "control": control, "position": position }),
            )
            .await
    };
    let w = |shift: bool| json!({ "kind": "key", "code": "KeyW", "shift": shift });
    let goal = || json!({ "kind": "event", "name": "goal" });
    for (control, position, input, reads) in [
        (w(true), 1.0, "frame_width", json!(1920)),
        (w(false), 0.0, "frame_width", json!(640)),
        (goal(), 0.5, "gain", json!(2.0)),
        (goal(), 1.0, "gain", json!(4.0)),
    ] {
        let taken = report(&project_id, control, position).await;
        assert_eq!(taken["result"]["project_id"], project_id, "{taken}");
        engine.the_mixer_reads(&project_id, input, reads).await;
    }

    for (named, control, position, why) in [
        ("another", goal(), 1.0, "no project `another` is open"),
        (&project_id, goal(), 1.5, "from 0 to 1"),
        (
            &project_id,
            json!({ "kind": "osc", "address": "/fader" }),
            1.0,
            "hears MIDI controls and OSC messages itself",
        ),
    ] {
        let refused = report(named, control, position).await;
        assert!(
            refused["error"]["message"]
                .as_str()
                .is_some_and(|words| words.contains(why)),
            "{refused}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn another_program_sends_an_event_the_project_listens_for_and_no_other() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = a_project_whose_main_comp_holds_a_mixer();
    let (project_id, served) = engine
        .the_comp_main_of_the_project_started_and_served(&project)
        .await;
    bound_to(
        &served,
        &project,
        json!({ "kind": "event", "name": "goal scored" }),
        (MIXER_NODE_UUID, "frame_width"),
        json!({ "behavior": "toggle", "low": 640, "high": 1920 }),
    )
    .await;
    let port = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .and_then(|listener| listener.local_addr())
        .expect("a loopback port binds")
        .port();
    let turned_on = served
        .control_call(
            "set_remote_events",
            json!({ "project_directory": project.path(), "taking": true, "port": port }),
        )
        .await;
    let token = turned_on["result"]["token"]
        .as_str()
        .unwrap_or_else(|| panic!("{turned_on}"))
        .to_owned();
    let sends = what_sends_events_to(port, token);

    assert_eq!(sends("another").await, 404);
    let learns_from = json!({ "seconds": 120, "project_directory": project.path() });
    let (learned, ()) = tokio::time::timeout(Duration::from_secs(60), async {
        tokio::join!(
            served.control_call("learn_external_control", learns_from),
            async {
                while sends("another").await == 404 {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            }
        )
    })
    .await
    .expect("an event is taken while a control is learned");
    assert_eq!(
        learned["result"]["control"],
        json!({ "kind": "event", "name": "another" })
    );
    assert_eq!(sends("another").await, 404, "nothing is learned any more");
    assert_eq!(sends("goal%20scored").await, 204);
    engine
        .the_mixer_reads(&project_id, "frame_width", json!(1920))
        .await;

    let listed = served
        .control_call(
            "list_external_controls",
            json!({ "project_directory": project.path() }),
        )
        .await;
    assert_eq!(listed["result"]["remote_events"]["taking"], true);
    assert!(listed["result"]["remote_events"]["token"].is_null());
}

/// The project is turned on and removed through a link to its folder, whose path is not the one
/// the runtime lists it under.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn removing_a_project_ends_its_remote_events_whatever_its_path_was() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = a_project_whose_main_comp_holds_a_mixer();
    let (_, served) = engine
        .the_comp_main_of_the_project_started_and_served(&project)
        .await;
    let links = a_temporary_directory_at_owner_only_mode().expect("a temporary folder");
    let linked = links.path().join("linked");
    std::os::unix::fs::symlink(project.path(), &linked).expect("the link is made");
    let port = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .and_then(|listener| listener.local_addr())
        .expect("a loopback port binds")
        .port();
    let turned_on = served
        .control_call(
            "set_remote_events",
            json!({ "project_directory": linked, "taking": true, "port": port }),
        )
        .await;
    assert_eq!(turned_on["result"]["remote_events"]["taking"], true);
    for operation in ["close_project", "remove_project"] {
        tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap_or_else(|refused| panic!("before {operation}: {refused}"));
        let queued = served
            .control_call(operation, json!({ "project_directory": linked }))
            .await;
        let finished = the_project_action_once_finished(
            &engine.operations_on_the_loaded_projects(),
            queued["result"]["action"]
                .as_str()
                .unwrap_or_else(|| panic!("{queued}")),
        )
        .await;
        assert_eq!(finished["state"], "done", "{operation}: {finished}");
    }
    tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .expect_err("nothing listens once the project is removed");
}

/// Sends the event of a name to `port` under `token`, answering the status.
fn what_sends_events_to(port: u16, token: String) -> impl AsyncFn(&str) -> u16 {
    async move |name: &str| {
        let (url, token) = (
            format!("http://127.0.0.1:{port}/events/{name}"),
            token.clone(),
        );
        tokio::task::spawn_blocking(move || {
            reqwest::blocking::Client::builder()
                .no_proxy()
                .build()
                .and_then(|client| client.post(url).bearer_auth(token).send())
                .expect("the event is answered")
                .status()
                .as_u16()
        })
        .await
        .expect("the request does not panic")
    }
}
