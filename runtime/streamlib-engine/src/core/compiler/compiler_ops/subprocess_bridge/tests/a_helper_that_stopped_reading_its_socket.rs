// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A helper that stops reading its socket is given up on within a bounded time, over a real
//! socket pair whose helper end is never read, with no GPU.

use std::io::Read;
use std::time::Duration;

use super::*;
use crate::core::nodes::OutOfProcessFarSideLinkDelivery;

const A_WRITE_STALLED_THIS_LONG_GIVES_THE_HELPER_UP: Duration = Duration::from_millis(200);

/// Far more than a socket pair buffers, so a helper that reads nothing stalls its write.
const BYTES_NO_SOCKET_BUFFERS: usize = 16 * 1024 * 1024;

/// Fail-without-fix: with no bound on the write, `hand_over_the_unlinked_input_values` blocks
/// for as long as the helper reads nothing, so no answer comes within the wait.
#[test]
fn a_helper_that_stopped_reading_is_given_up_on_and_its_pending_edit_refused() {
    let (parent_end, mut helper_end) = HelperProcessStream::pair().expect("socketpair");
    let parent_side = Arc::new(
        ParentSideOfOneSubprocessBridgeSharedByItsThreads::over_giving_up_on_a_write_stalled_for(
            parent_end,
            "Pstalled".to_owned(),
            A_WRITE_STALLED_THIS_LONG_GIVES_THE_HELPER_UP,
        )
        .expect("the parent side"),
    );
    let delivery = Arc::new(SubprocessBridgeLinkDelivery {
        node_display_name: "StalledNode".to_owned(),
        parent_side: Arc::clone(&parent_side),
    });
    let (answer, answered) = std::sync::mpsc::sync_channel(1);
    delivery
        .ask_the_far_sides_node_to_edit_its_contents(&serde_json::Map::new(), answer)
        .expect("a small edit fits in the socket's buffer");

    let mut input_values = serde_json::Map::new();
    input_values.insert(
        "blob".to_owned(),
        "x".repeat(BYTES_NO_SOCKET_BUFFERS).into(),
    );
    let (written_to, written) = std::sync::mpsc::channel();
    let writing = Arc::clone(&delivery);
    std::thread::spawn(move || {
        let _ = written_to.send(writing.hand_over_the_unlinked_input_values(&input_values, &[]));
    });

    let refusal = written
        .recv_timeout(Duration::from_secs(5))
        .expect("the write gives up within a bounded time")
        .expect_err("a write the helper never takes fails");
    assert!(
        refusal.to_string().contains("stopped reading its socket"),
        "{refusal}"
    );
    assert!(parent_side.the_subprocess_was_given_up_on());
    let edit_refused = answered
        .try_recv()
        .expect("the pending edit is answered")
        .expect_err("with a refusal");
    assert!(
        edit_refused.contains("'Pstalled' stopped reading its socket"),
        "{edit_refused}"
    );

    helper_end
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("a read timeout on the helper end");
    let mut everything_the_helper_was_sent = Vec::new();
    helper_end
        .read_to_end(&mut everything_the_helper_was_sent)
        .expect("the socket is shut down, so the helper reads to its end");
    assert!(
        everything_the_helper_was_sent.len() < BYTES_NO_SOCKET_BUFFERS,
        "the cut frame is the last the helper is sent"
    );
}
