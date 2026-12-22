// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What one frame's scope sets and keeps: bytes of a value no pass takes
//! checked at its size, one frame of a program open at a time, a draw's
//! counts merged at each place on their own, and the GPU times an answer
//! that raises carries kept for the next frame that runs.

use std::sync::{Arc, Mutex};

use streamlib::sdk::iceoryx2::{
    FrameProgramAnsweredGpuTime, FrameProgramTickOutcome, FrameProgramTickRefusal,
};

use super::tests::{
    DECLARE_A_DRAW_OF_LIT, StandInEngine, answered, run_against_a_stand_in_parent, words_at,
};

/// Bytes set for a value no pass takes are refused at a size other than
/// the value's own, as a value a pass takes is.
#[test]
fn bytes_set_for_a_value_no_pass_takes_are_refused_at_another_size() {
    let engine = StandInEngine::answering_each(FrameProgramTickOutcome::Submitted);
    run_against_a_stand_in_parent(
        &engine,
        r#"
replies.append(retained(epoch=1, arena_bytes=16, slots=[slot(0, "push_constants", 0, 16)]))
with program.declare() as declaration:
    color = declaration.per_frame_bytes("color", bytes(16))
    taken_by_no_pass = declaration.per_frame_bytes("taken-by-no-pass", bytes(8))
    declaration.draw(paint, bindings={}, color_targets=["target"], extent=(8, 8), vertex_count=3, push_constants=color)
with program.frame() as frame:
    another_size = raised(lambda: frame.set(taken_by_no_pass, bytes(32)))
    assert isinstance(another_size, ValueError) and "is 8 bytes, not 32" in str(another_size), repr(another_size)
    frame.set(taken_by_no_pass, bytes(8))
"#,
    );
}

/// A second frame of a program is refused while one is open, so neither
/// leaves the values it set for the other to overwrite; once the open one
/// is left, by its end or by a raise, the next opens, from the values the
/// one before left.
#[test]
fn a_second_frame_of_a_program_is_refused_while_one_is_open() {
    let engine = StandInEngine::answering_each(FrameProgramTickOutcome::Submitted);
    run_against_a_stand_in_parent(
        &engine,
        &format!(
            r#"{DECLARE_A_DRAW_OF_LIT}
first = program.frame()
second = program.frame()
first.__enter__()
overlapping = raised(lambda: second.__enter__())
assert isinstance(overlapping, RuntimeError), repr(overlapping)
assert "another frame of it is open" in str(overlapping), str(overlapping)
first.set(tint, bytes([7] * 16))
first.__exit__(None, None, None)
with second:
    pass
def left_by_a_raise():
    with program.frame():
        raise ValueError("the frame did not finish")
assert str(raised(left_by_a_raise)) == "the frame did not finish"
with program.frame():
    pass
"#
        ),
    );

    let first = engine.next_delta();
    assert_eq!(&first.arena[0..16], &[7u8; 16], "the first frame's setting");
    let second = engine.next_delta();
    assert_eq!(
        &second.arena[0..16],
        &[7u8; 16],
        "the second frame holds what the first set"
    );
    assert_eq!(engine.next_delta().tick, 3, "a frame opens after a raise");
}

/// A draw's counts named by two draws are set at each draw's place from
/// that draw's own counts: a count left `None` holds what that draw held.
#[test]
fn draw_counts_named_by_two_draws_are_merged_at_each_place_on_their_own() {
    let engine = StandInEngine::answering_each(FrameProgramTickOutcome::Submitted);
    run_against_a_stand_in_parent(
        &engine,
        r#"
replies.append(retained(
    epoch=1,
    arena_bytes=56,
    slots=[slot(0, "draw_counts", 0, 28), slot(1, "draw_counts", 28, 28)],
))
with program.declare() as declaration:
    counts = declaration.per_frame_draw_counts("counts")
    declaration.draw(paint, bindings={}, color_targets=["target"], extent=(8, 8), vertex_count=3, push_constants=bytes(16), draw_counts=counts)
    declaration.draw(paint, bindings={}, color_targets=["target"], extent=(8, 8), vertex_count=6, push_constants=bytes(16), draw_counts=counts)
with program.frame() as frame:
    frame.set_draw_counts(counts, instance_count=4)
"#,
    );

    let delta = engine.next_delta();
    assert_eq!(
        words_at(&delta, 0, 7),
        vec![3, 0, 0, 0, 0, 4, 0],
        "the first draw's counts"
    );
    assert_eq!(
        words_at(&delta, 28, 7),
        vec![6, 0, 0, 0, 0, 4, 0],
        "the second draw keeps its own vertex count"
    );
}

/// The GPU times an answer carries are each handed to the node once, by
/// the next frame that runs, when the answer carrying them dropped its
/// frame or refused it.
#[test]
fn gpu_times_carried_by_a_dropped_or_refused_answer_arrive_with_the_next_frame_that_runs() {
    let next_answers = Arc::new(Mutex::new(vec![
        FrameProgramTickOutcome::Submitted,
        FrameProgramTickOutcome::Submitted,
        FrameProgramTickOutcome::DroppedAtTheFramesInFlightBudget,
        FrameProgramTickOutcome::Refused,
        FrameProgramTickOutcome::Submitted,
        FrameProgramTickOutcome::Submitted,
    ]));
    let engine = StandInEngine::answering(move |delta| {
        let outcome = next_answers.lock().unwrap().remove(0);
        let mut answer = answered(delta, outcome);
        let carried = match delta.tick {
            3 => Some((1, 2_000_000)),
            4 => Some((2, 1_000_000)),
            _ => None,
        };
        if let Some((tick, gpu_ns)) = carried {
            answer.gpu_times[0] = FrameProgramAnsweredGpuTime {
                tick,
                pass: 0,
                pad: [0; 2],
                passes_left_out: 0,
                gpu_ns,
            };
            answer.gpu_times_count = 1;
        }
        if outcome == FrameProgramTickOutcome::Refused {
            answer = answer.refusing(FrameProgramTickRefusal::RunRefused, Some(0), None);
        }
        answer
    });
    run_against_a_stand_in_parent(
        &engine,
        &format!(
            r#"{DECLARE_A_DRAW_OF_LIT}
def run_a_frame():
    with program.frame() as frame:
        pass
    return frame
def times_of(frame):
    return [(times.tick, times.gpu_time_of_each_pass) for times in frame.gpu_times_of_completed_ticks]
assert times_of(run_a_frame()) == []
assert times_of(run_a_frame()) == []
assert isinstance(raised(run_a_frame), FrameDroppedAtTheFramesInFlightBudget)
assert isinstance(raised(run_a_frame), FrameProgramRefused)
fifth = run_a_frame()
assert fifth.tick == 5
assert times_of(fifth) == [(1, [("lit", 2.0)]), (2, [("lit", 1.0)])], times_of(fifth)
assert times_of(run_a_frame()) == [], "each time is handed over once"
"#
        ),
    );
}
