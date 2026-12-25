// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A texture a spawned helper acquires over its bridge is recorded as handed to
//! the process the helper runs in, which alone may draw into it.

use super::*;

use std::io::{BufRead, BufReader};

use crate::core::test_support::rig_only_capability_skip::{
    RigOnlyCapability, skip_unless_this_machine_has,
};
use crate::core::test_support::{LiveSurfaceShareServiceForATest, gpu_sandbox_or_skip};

/// A helper that acquires one texture over its bridge, writes the answer it
/// gets to its standard output, and stays until it is stopped.
const A_HELPER_THAT_ACQUIRES_A_TEXTURE: &str = r#"
import json, os, socket, struct, time
bridge = socket.socket(fileno=int(os.environ["STREAMLIB_ESCALATE_FD"]))
bridge.settimeout(30)
request = json.dumps({
    "rpc": "escalate_request",
    "op": "acquire_texture",
    "request_id": "r-acquire",
    "width": 64,
    "height": 64,
    "format": "rgba8_unorm",
    "usage": ["texture_binding", "copy_src"],
}).encode()
bridge.sendall(struct.pack(">I", len(request)) + request)
def read(count):
    data = b""
    while len(data) < count:
        received = bridge.recv(count - len(data))
        if not received:
            raise SystemExit("the bridge closed before it answered")
        data += received
    return data
(length,) = struct.unpack(">I", read(4))
print(read(length).decode(), flush=True)
time.sleep(60)
"#;

/// Fail-without-fix: leave the helper's process out of what its bridge
/// answers against, and its acquisition is refused; record this process
/// instead, and the helper is told it may not draw into its own texture.
#[test]
fn a_texture_a_spawned_helper_acquires_is_recorded_under_the_helpers_process() {
    const TEST: &str = "a_texture_a_spawned_helper_acquires_is_recorded_under_the_helpers_process";
    let Some(sandbox) = gpu_sandbox_or_skip(TEST) else {
        return;
    };
    let gpu = sandbox.host_inner().clone();
    let service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let mut host = spawn_host_for_test();
    let mut command = Command::new("python3");
    command
        .arg("-c")
        .arg(A_HELPER_THAT_ACQUIRES_A_TEXTURE)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    detach_child_from_the_terminal_and_bind_its_lifetime_to_ours(&mut command);
    give_the_child_no_descriptor_beyond_stdio(&mut command);
    let mut escalate_transport =
        EscalateTransport::attach(&mut command).expect("an escalate socketpair");
    let mut child = command.spawn().expect("the stub helper to start");
    escalate_transport.release_child_end(&child);
    let helper_process_id = child.id();
    let helper_output = child.stdout.take().expect("its output is piped");

    let what_the_node_reaches = host.what_the_node_reaches.clone();
    let bridge = host
        .take_the_helper_process_over_bridging_to_it(
            child,
            escalate_transport,
            sandbox,
            what_the_node_reaches,
            None,
        )
        .expect("a bridge to the helper");
    host.bridge = Some(bridge);

    let mut answered = String::new();
    BufReader::new(helper_output)
        .read_line(&mut answered)
        .expect("the helper's output reads");
    let recorded_as_handed_to = answered_with_a_handle(&answered)
        .and_then(|handle_id| gpu.producer_registered_texture_for_surface_id(&handle_id))
        .and_then(|registration| {
            let completion_timeline = registration.completion_timeline()?;
            Some(
                [helper_process_id, std::process::id()]
                    .map(|process_id| completion_timeline.the_process_may_signal_it(process_id)),
            )
        });
    host.take_the_helper_process_group_down();
    host.join_the_threads_of_every_bridge_its_failed_setup_tore_down();
    service.stop();

    assert!(
        answered_with_a_handle(&answered).is_some(),
        "the helper's acquisition is not answered with a texture: {answered:?}"
    );
    // An acquired texture carries a completion timeline only where one exports.
    if skip_unless_this_machine_has(
        RigOnlyCapability::TimelineSemaphoreExport,
        gpu.gpu_capabilities().supports_semaphore_export,
    ) {
        return;
    }
    assert_eq!(
        recorded_as_handed_to,
        Some([true, false]),
        "whether the texture is recorded as the helper's own, and as this process's"
    );
}

/// The handle id an escalate answer names, where it succeeded.
fn answered_with_a_handle(answered: &str) -> Option<String> {
    let answer: serde_json::Value = serde_json::from_str(answered).ok()?;
    (answer["result"] == "ok").then(|| answer["handle_id"].as_str().map(str::to_owned))?
}
