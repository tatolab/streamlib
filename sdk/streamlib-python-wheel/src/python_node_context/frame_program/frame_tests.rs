// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A frame's writes refused whole, two programs of one helper on its one
//! channel, the GPU times of earlier ticks named across a declaration, the
//! one program a node keeps per name, the tick of the beat a delta names, a
//! raising declaration's own raise, and a reply naming more histories than a
//! delta resets.

use streamlib::sdk::execution::continuous_schedule::{
    TickOfARun, WhatTheTickCounts, run_on_a_tick,
};
use streamlib::sdk::iceoryx2::{FrameProgramAnsweredGpuTime, FrameProgramTickOutcome};

use super::tests::{DECLARE_A_DRAW_OF_LIT, StandInEngine, answered, run_against_a_stand_in_parent};

/// A set of the wrong size, or of a value of another kind, is refused and
/// writes nothing, so the frame sends what it held; and a value of bytes
/// one pass takes at a size other than its own is refused at its
/// declaration.
#[test]
fn a_refused_write_leaves_the_frame_whole_and_a_value_of_another_size_is_refused() {
    let engine = StandInEngine::answering_each(FrameProgramTickOutcome::Submitted);
    run_against_a_stand_in_parent(
        &engine,
        &format!(
            r#"{DECLARE_A_DRAW_OF_LIT}
with program.frame() as frame:
    wrong_size = raised(lambda: frame.set(tint, bytes([5] * 32)))
    assert isinstance(wrong_size, ValueError) and "is 16 bytes, not 32" in str(wrong_size), str(wrong_size)
    wrong_kind = raised(lambda: frame.set(counts, bytes([5] * 28)))
    assert "set it with `set_draw_counts`" in str(wrong_kind), str(wrong_kind)
    past_the_candidates = raised(lambda: frame.choose(source, 2))
    assert isinstance(past_the_candidates, ValueError), repr(past_the_candidates)

replies.append(retained(
    epoch=4,
    arena_bytes=48,
    slots=[slot(0, "push_constants", 0, 16), slot(1, "push_constants", 16, 32)],
))
def declare_a_value_one_pass_takes_at_another_size():
    with program.declare() as declaration:
        shared = declaration.per_frame_bytes("shared", bytes(16))
        declaration.draw(paint, bindings={{}}, color_targets=["target"], extent=(8, 8), vertex_count=3, push_constants=shared)
        declaration.draw(paint, bindings={{}}, color_targets=["target"], extent=(8, 8), vertex_count=3, push_constants=shared)
another_size = raised(declare_a_value_one_pass_takes_at_another_size)
assert isinstance(another_size, FrameProgramRefused), repr(another_size)
assert 'per-frame value "shared" holds 16 bytes, and the engine lays out 32' in str(another_size), str(another_size)
assert program.epoch == 3, "the program keeps the declaration it had"
"#
        ),
    );

    let delta = engine.next_delta();
    assert_eq!(
        &delta.arena[0..16],
        &(0u8..16).collect::<Vec<_>>()[..],
        "the refused writes wrote nothing"
    );
    assert_eq!(delta.arena[60], 0, "the refused choice wrote nothing");
}

/// Two programs of one helper hand their deltas over its one channel, each
/// delta carrying its own program's id, epoch and arena, frames of the two
/// alternating; the delta service holds one publisher, so the second
/// program's channel is the first's.
#[test]
fn two_programs_of_one_helper_alternate_frames_over_its_one_channel() {
    let engine = StandInEngine::answering_each(FrameProgramTickOutcome::Submitted);
    run_against_a_stand_in_parent(
        &engine,
        r#"
second = gpu.frame_program("second")
for (named, program_id, filled) in ((program, 41, 1), (second, 42, 2)):
    replies.append(retained(epoch=1, arena_bytes=16, slots=[slot(0, "push_constants", 0, 16)], program_id=program_id))
    with named.declare() as declaration:
        color = declaration.per_frame_bytes("color", bytes([filled] * 16))
        declaration.draw(paint, bindings={}, color_targets=["target"], extent=(8, 8), vertex_count=3, push_constants=color)
for _ in range(2):
    with program.frame():
        pass
    with second.frame():
        pass
"#,
    );

    let deltas: Vec<_> = (0..4).map(|_| engine.next_delta()).collect();
    assert_eq!(
        deltas
            .iter()
            .map(|delta| (delta.program_id, delta.tick, delta.arena[0]))
            .collect::<Vec<_>>(),
        vec![(41, 1, 1), (42, 1, 2), (41, 2, 1), (42, 2, 2)],
        "each delta names its own program, tick and arena"
    );
}

/// The GPU times an answer carries are grouped by the tick they are of and
/// named by the declaration that tick ran, a tick before a declaration and
/// one after it each by its own.
#[test]
fn gpu_times_are_grouped_by_tick_and_named_by_the_declaration_each_ran() {
    let engine = StandInEngine::answering(|delta| {
        let mut answer = answered(delta, FrameProgramTickOutcome::Submitted);
        if delta.tick == 3 {
            let times = [(1, 0, 2_000_000), (2, 0, 1_000_000)];
            for (entry, (tick, pass, gpu_ns)) in answer.gpu_times.iter_mut().zip(times) {
                *entry = FrameProgramAnsweredGpuTime {
                    tick,
                    pass,
                    pad: [0; 2],
                    passes_left_out: 0,
                    gpu_ns,
                };
            }
            answer.gpu_times_count = 2;
        }
        answer
    });
    run_against_a_stand_in_parent(
        &engine,
        &format!(
            r#"{DECLARE_A_DRAW_OF_LIT}
with program.frame():
    pass
replies.append(retained(epoch=4, arena_bytes=0, slots=[]))
with program.declare() as declaration_again:
    declaration_again.draw(paint, bindings={{}}, color_targets=["target"], extent=(8, 8), vertex_count=3, push_constants=bytes(16), name="tinted")
with program.frame():
    pass
with program.frame() as frame:
    pass
assert frame.tick == 3
assert [(times.tick, times.gpu_time_of_each_pass) for times in frame.gpu_times_of_completed_ticks] == [
    (1, [("lit", 2.0)]),
    (2, [("tinted", 1.0)]),
], [(times.tick, times.gpu_time_of_each_pass) for times in frame.gpu_times_of_completed_ticks]
"#
        ),
    );
}

/// A node keeps one program per name: asking for one name again answers the
/// same object, another name another.
#[test]
fn a_node_keeps_one_program_object_per_name() {
    let engine = StandInEngine::answering_each(FrameProgramTickOutcome::Submitted);
    run_against_a_stand_in_parent(
        &engine,
        r#"
assert gpu.frame_program("blur") is program
assert gpu.frame_program("blur") is gpu.frame_program("blur")
assert gpu.frame_program("other") is not program
"#,
    );
}

/// A declaration left by a raise propagates that raise, even when a kernel
/// it recorded was released in it.
#[test]
fn a_raising_declaration_keeps_its_own_raise() {
    let engine = StandInEngine::answering_each(FrameProgramTickOutcome::Submitted);
    run_against_a_stand_in_parent(
        &engine,
        r#"
def declare_and_raise():
    with program.declare() as declaration:
        declaration.dispatch(compute, bindings={"destination": "surface-a"}, group_count=(1, 1, 1))
        compute.close()
        raise ValueError("the declaration did not finish")
kept = raised(declare_and_raise)
assert isinstance(kept, ValueError) and str(kept) == "the declaration did not finish", repr(kept)
assert sent == [], sent
"#,
    );
}

/// A reply naming more temporal histories than a delta's reset bits number
/// is refused at the declaration.
#[test]
fn a_reply_naming_more_histories_than_a_delta_resets_is_refused() {
    let engine = StandInEngine::answering_each(FrameProgramTickOutcome::Submitted);
    run_against_a_stand_in_parent(
        &engine,
        r#"
replies.append(retained(epoch=1, arena_bytes=0, slots=[], histories=[f"history-{n}" for n in range(65)]))
def declare():
    with program.declare() as declaration:
        declaration.draw(paint, bindings={}, color_targets=["target"], extent=(8, 8), vertex_count=3, push_constants=bytes(16))
refused = raised(declare)
assert isinstance(refused, FrameProgramRefused), repr(refused)
assert "65 temporal histories" in str(refused), str(refused)
"#,
    );
}

/// A frame's delta names the tick of the project's beat its run is on, the
/// zeroth and one before it as any other; a frame of a run on an interval of
/// its own, or of no run, names none.
///
/// Red with the tick unwritten: no delta names one.
#[test]
fn a_frame_s_delta_names_the_beat_tick_of_its_run() {
    let run_a_frame = || {
        let engine = StandInEngine::answering_each(FrameProgramTickOutcome::Submitted);
        run_against_a_stand_in_parent(
            &engine,
            &format!("{DECLARE_A_DRAW_OF_LIT}\nwith program.frame():\n    pass\n"),
        );
        engine.next_delta().beat_tick()
    };
    let on_a_tick = |index, counts| TickOfARun {
        index,
        pace_ns: 0,
        dt_ns: 0,
        ticks_skipped: 0,
        counts,
    };

    for index in [7, 0, -3] {
        let on_the_beat = on_a_tick(index, WhatTheTickCounts::TheProjectsBeat);
        assert_eq!(run_on_a_tick(on_the_beat, run_a_frame), Some(index));
    }
    let on_an_interval = on_a_tick(7, WhatTheTickCounts::AnIntervalOfItsOwn);
    assert_eq!(run_on_a_tick(on_an_interval, run_a_frame), None);
    assert_eq!(run_a_frame(), None);
}
