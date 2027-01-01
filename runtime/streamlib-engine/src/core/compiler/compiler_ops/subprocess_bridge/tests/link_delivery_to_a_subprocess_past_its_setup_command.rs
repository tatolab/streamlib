// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Links handed to a subprocess after its setup command, over a real
//! socketpair, with no GPU capability in reach.

use super::*;
use crate::core::execution::ProcessExecution;
use crate::core::nodes::OutOfProcessLinkWiringEnvelope;
use crate::core::test_support::CapturedTracingEvents;

struct LinkDeliveryWithTheSubprocessEndInHand {
    delivery: SubprocessBridgeLinkDelivery,
    subprocess_end_reader: BufReader<HelperProcessStream>,
}

fn link_delivery_with_the_subprocess_end_in_hand() -> LinkDeliveryWithTheSubprocessEndInHand {
    let (parent_end, subprocess_end) = HelperProcessStream::pair().expect("socketpair");
    subprocess_end
        .set_read_timeout(Some(Duration::from_millis(200)))
        .expect("a read timeout on the subprocess end");
    LinkDeliveryWithTheSubprocessEndInHand {
        delivery: SubprocessBridgeLinkDelivery {
            node_display_name: "BlurNode".to_string(),
            parent_side: Arc::new(
                ParentSideOfOneSubprocessBridgeSharedByItsThreads::over(
                    parent_end,
                    "Pblur".to_string(),
                )
                .expect("clone the parent end"),
            ),
        },
        subprocess_end_reader: BufReader::new(subprocess_end),
    }
}

/// The helper is sent a set of beat inbound links once: telling it the set
/// it already holds sends nothing, and a changed set is sent.
///
/// Fail-without-fix: send every telling, and the second frame on the wire
/// is the same set again.
#[test]
fn a_helper_is_sent_a_set_of_beat_inbound_links_it_holds_no_more() {
    let LinkDeliveryWithTheSubprocessEndInHand {
        delivery,
        mut subprocess_end_reader,
    } = link_delivery_with_the_subprocess_end_in_hand();
    let envelope =
        OutOfProcessLinkWiringEnvelope::for_a_far_side_driven_in(ProcessExecution::Reactive);
    let link_ids =
        |ids: &[&str]| -> Arc<[String]> { ids.iter().map(|id| id.to_string()).collect() };
    envelope
        .tell_the_far_side_its_beat_inbound_links_on_a_free_clock(link_ids(&["L-a"]))
        .expect("a helper not set up yet takes them with its setup command");
    envelope
        .send_the_setup_command_then_hand_every_later_link_over(|_| Ok(()), delivery)
        .expect("the setup command goes out");
    for told in [
        link_ids(&["L-a"]),
        link_ids(&["L-a", "L-b"]),
        link_ids(&["L-a", "L-b"]),
        link_ids(&["L-a"]),
    ] {
        envelope
            .tell_the_far_side_its_beat_inbound_links_on_a_free_clock(told)
            .expect("a live helper is told");
    }

    assert_eq!(
        read_frame(&mut subprocess_end_reader).expect("the first set"),
        serde_json::json!({"cmd": "set_beat_inbound_links", "link_ids": ["L-a", "L-b"]})
    );
    assert_eq!(
        read_frame(&mut subprocess_end_reader).expect("the changed set"),
        serde_json::json!({"cmd": "set_beat_inbound_links", "link_ids": ["L-a"]})
    );
    assert!(
        read_frame(&mut subprocess_end_reader).is_err(),
        "nothing more is sent"
    );
}

fn late_input_link() -> serde_json::Value {
    serde_json::json!({"link_id": "L-late", "name": "frames_from_upstream"})
}

fn command_id_of_the_frame(frame: &serde_json::Value) -> OutOfProcessCommandId {
    out_of_process_command_id_of(frame).expect("a command expecting an answer carries its id")
}

/// The race at the seam the compiler drives: a link handed over, unwired
/// and handed over again before the subprocess's first answer is read.
/// The subprocess answers in order, the first attempt opened and the
/// second refused.
///
/// Fail-without-fix: match the answer by link id alone and the first
/// answer settles the second attempt's cell, so the link reads `wired`
/// though its new wiring failed.
#[test]
fn a_link_wired_again_before_its_first_answer_reads_as_the_second_attempt_answered() {
    let LinkDeliveryWithTheSubprocessEndInHand {
        delivery,
        mut subprocess_end_reader,
    } = link_delivery_with_the_subprocess_end_in_hand();
    delivery
        .hand_over_a_link_wired_after_setup(
            PortDirection::Input,
            &late_input_link(),
            OutOfProcessLinkWireReply::awaiting_the_far_sides_answer(),
        )
        .expect("a live subprocess takes the link");
    let first_attempt =
        command_id_of_the_frame(&read_frame(&mut subprocess_end_reader).expect("wire_link"));
    delivery
        .tell_the_far_side_a_link_was_unwired(
            PortDirection::Input,
            "frames_from_upstream",
            "L-late",
        )
        .expect("a live subprocess is told");
    read_frame(&mut subprocess_end_reader).expect("the unwire_link frame");
    let second_attempts_cell = OutOfProcessLinkWireReply::awaiting_the_far_sides_answer();
    delivery
        .hand_over_a_link_wired_after_setup(
            PortDirection::Input,
            &late_input_link(),
            Arc::clone(&second_attempts_cell),
        )
        .expect("a live subprocess takes the link again");
    let second_attempt =
        command_id_of_the_frame(&read_frame(&mut subprocess_end_reader).expect("wire_link"));
    assert_ne!(
        first_attempt, second_attempt,
        "each attempt goes out with an id of its own"
    );

    let awaiting = &delivery.parent_side.links_awaiting_their_wire_reply;
    assert_eq!(
        awaiting.note_the_far_sides_answer_to(
            first_attempt,
            "L-late",
            OutOfProcessLinkWireOutcome::OpenedByTheFarSide
        ),
        OutOfProcessLinkWireAnswerNoted::DroppedAsTheAnswerToACanceledAttempt
    );
    assert_eq!(
        awaiting.note_the_far_sides_answer_to(
            second_attempt,
            "L-late",
            OutOfProcessLinkWireOutcome::RefusedByTheFarSide {
                reason: "no such service".to_string()
            }
        ),
        OutOfProcessLinkWireAnswerNoted::SettledItsAttempt
    );
    assert_eq!(
        second_attempts_cell.the_far_sides_answer(),
        Some(OutOfProcessLinkWireOutcome::RefusedByTheFarSide {
            reason: "no such service".to_string()
        }),
        "the link reads its second attempt's own answer, never the first attempt's"
    );
}

#[test]
fn a_link_handed_over_goes_out_as_a_wire_link_frame_and_its_answer_lands_on_its_cell() {
    let LinkDeliveryWithTheSubprocessEndInHand {
        delivery,
        mut subprocess_end_reader,
    } = link_delivery_with_the_subprocess_end_in_hand();

    let reply = OutOfProcessLinkWireReply::awaiting_the_far_sides_answer();
    delivery
        .hand_over_a_link_wired_after_setup(
            PortDirection::Input,
            &late_input_link(),
            Arc::clone(&reply),
        )
        .expect("a live subprocess takes the link");

    let wire_link =
        read_frame(&mut subprocess_end_reader).expect("the frame reached the subprocess");
    let command_id = command_id_of_the_frame(&wire_link);
    assert_eq!(
        wire_link,
        serde_json::json!({
            "cmd": "wire_link",
            "command_id": command_id,
            "direction": "input",
            "link": late_input_link(),
        })
    );
    assert_eq!(
        delivery
            .parent_side
            .links_awaiting_their_wire_reply
            .note_the_far_sides_answer_to(
                command_id,
                "L-late",
                OutOfProcessLinkWireOutcome::OpenedByTheFarSide
            ),
        OutOfProcessLinkWireAnswerNoted::SettledItsAttempt,
        "the cell is registered for the answer the reader routes"
    );
    assert_eq!(
        reply.the_far_sides_answer(),
        Some(OutOfProcessLinkWireOutcome::OpenedByTheFarSide)
    );
}

#[test]
fn an_unwired_link_goes_out_unanswered_and_stops_waiting_on_its_answer() {
    let LinkDeliveryWithTheSubprocessEndInHand {
        delivery,
        mut subprocess_end_reader,
    } = link_delivery_with_the_subprocess_end_in_hand();
    delivery
        .hand_over_a_link_wired_after_setup(
            PortDirection::Input,
            &late_input_link(),
            OutOfProcessLinkWireReply::awaiting_the_far_sides_answer(),
        )
        .expect("a live subprocess takes the link");
    let wire_link = command_id_of_the_frame(
        &read_frame(&mut subprocess_end_reader).expect("the wire_link frame"),
    );

    delivery
        .tell_the_far_side_a_link_was_unwired(
            PortDirection::Input,
            "frames_from_upstream",
            "L-late",
        )
        .expect("a live subprocess is told");

    assert_eq!(
        read_frame(&mut subprocess_end_reader).expect("the frame reached the subprocess"),
        serde_json::json!({
            "cmd": "unwire_link",
            "direction": "input",
            "port": "frames_from_upstream",
            "link_id": "L-late",
        })
    );
    assert_eq!(
        delivery
            .parent_side
            .links_awaiting_their_wire_reply
            .note_the_far_sides_answer_to(
                wire_link,
                "L-late",
                OutOfProcessLinkWireOutcome::OpenedByTheFarSide
            ),
        OutOfProcessLinkWireAnswerNoted::DroppedAsTheAnswerToACanceledAttempt,
        "a link on its way out is owed no answer"
    );
}

#[test]
fn a_bridge_that_gave_up_refuses_a_link_and_tells_nobody_of_an_unwire() {
    let LinkDeliveryWithTheSubprocessEndInHand {
        delivery,
        mut subprocess_end_reader,
    } = link_delivery_with_the_subprocess_end_in_hand();
    delivery.parent_side.give_up_on_the_subprocess("is gone");

    let refused = delivery
        .hand_over_a_link_wired_after_setup(
            PortDirection::Input,
            &late_input_link(),
            OutOfProcessLinkWireReply::awaiting_the_far_sides_answer(),
        )
        .expect_err("a subprocess the bridge gave up on opens no port");
    assert!(
        refused
            .to_string()
            .contains("'BlurNode' (Pblur) has failed"),
        "the refusal names the node; got {refused}"
    );
    delivery
        .tell_the_far_side_a_link_was_unwired(
            PortDirection::Input,
            "frames_from_upstream",
            "L-late",
        )
        .expect("a subprocess that is gone needs no telling");
    assert!(
        read_frame(&mut subprocess_end_reader).is_err(),
        "nothing was written to a subprocess the bridge gave up on"
    );
}

/// A helper its host gave up on while still alive refuses the links it
/// still owed an answer for, so a later disconnect leaves nothing
/// waiting and the helper's eventual death refuses nothing.
///
/// Fail-without-fix: give up without refusing what the helper owed, and
/// the link reads pending until the death refuses a link the graph no
/// longer has.
#[test]
fn a_helper_given_up_on_refuses_what_it_owed_and_its_death_refuses_nothing_after() {
    let LinkDeliveryWithTheSubprocessEndInHand {
        delivery,
        mut subprocess_end_reader,
    } = link_delivery_with_the_subprocess_end_in_hand();
    let parent_side = Arc::clone(&delivery.parent_side);
    let envelope =
        OutOfProcessLinkWiringEnvelope::for_a_far_side_driven_in(ProcessExecution::Reactive);
    envelope
        .send_the_setup_command_then_hand_every_later_link_over(|_| Ok(()), delivery)
        .expect("the setup command goes out");
    let answer_cell = envelope
        .record_a_link_and_hand_it_to_a_far_side_past_its_setup_command(
            PortDirection::Input,
            late_input_link(),
        )
        .expect("a live subprocess takes the link")
        .expect("a link handed over waits on its answer");
    read_frame(&mut subprocess_end_reader).expect("the wire_link frame");

    envelope.refuse_every_later_link_because_the_far_side_is_gone(
        refusal_of_a_link_into_a_helper_process_that_failed("BlurNode", "Pblur"),
    );
    assert!(
        matches!(
            answer_cell.the_far_sides_answer(),
            Some(OutOfProcessLinkWireOutcome::RefusedByTheFarSide { .. })
        ),
        "a link its helper still owed an answer for reads error once the host gives up"
    );

    envelope
        .forget_a_link_and_tell_a_far_side_past_its_setup_command(
            PortDirection::Input,
            "frames_from_upstream",
            "L-late",
        )
        .expect("a far side given up on needs no telling");
    assert!(
        read_frame(&mut subprocess_end_reader).is_err(),
        "a helper given up on is told nothing"
    );
    let ((), warnings) = CapturedTracingEvents::warnings_captured_while(|| {
        parent_side.give_up_on_the_subprocess("is gone")
    });
    assert!(
        warnings.is_empty(),
        "the helper's death refuses no link: {warnings:?}"
    );
}
