// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A frame answers where its time went as a pass list's submission does, and
//! the GPU's time on each earlier tick's whole submission; a frame whose
//! texture the engine could not hold raises naming that texture by the name
//! its declaration gave it; and a declaration numbers the textures the
//! engine holds for it first, in the order declared.

use streamlib::sdk::iceoryx2::{
    FrameProgramAnsweredGpuTime, FrameProgramTickOutcome, FrameProgramTickRefusal,
};

use super::tests::{StandInEngine, answered, run_against_a_stand_in_parent};

/// A program whose one draw paints the transient `light` of the program's
/// extent, then copies it into `target`: resource 0 the transient, 1 the
/// target.
const DECLARE_A_DRAW_THROUGH_A_TRANSIENT: &str = r#"
replies.append(retained(epoch=1, arena_bytes=0, slots=[]))
with program.declare(extent=(8, 8)) as declaration:
    light = declaration.transient_of_the_extent("light", "rgba16_float", ["render_attachment", "texture_binding", "copy_src"])
    declaration.draw(paint, bindings={}, color_targets=[light], extent=declaration.of_the_extent(), vertex_count=3, push_constants=bytes(16), name="lit")
    declaration.copy(light, "target", name="out")
"#;

/// A frame that ran answers the engine's read of its delta, the wire and
/// the rest of the engine's handling from the times its answer carries, and
/// when it was sent and answered; and the GPU's time on an earlier tick's
/// whole submission rides with that tick's passes' times.
///
/// Red with a frame answering only the engine's resolution, recording and
/// wait: it has no `wire_ms`.
#[test]
fn a_frame_answers_its_submission_split_and_each_tick_s_whole_gpu_time() {
    let engine = StandInEngine::answering(|delta| {
        let mut answer = answered(delta, FrameProgramTickOutcome::Submitted);
        answer.decode_ns = 250_000;
        answer.binding_resolution_ns = 500_000;
        answer.cpu_ns_through_the_submit = 1_000_000;
        answer.gpu_wait_ns = 2_000_000;
        answer.handled_ns = 4_000_000;
        answer.bytes_of_requests_read_from_the_helpers_sockets = 512;
        answer.host_waits_on_gpu_work_ns = 1_500_000;
        answer.host_waits_on_gpu_work_in_the_submission_ns = 500_000;
        answer.frames_in_flight = 2;
        if delta.tick == 2 {
            answer.gpu_times[0] = FrameProgramAnsweredGpuTime {
                tick: 1,
                pass: 0,
                pad: [0; 2],
                passes_left_out: 0,
                gpu_ns: 2_000_000,
            };
            answer.gpu_times[1] = FrameProgramAnsweredGpuTime::of_the_whole_tick(1, 3_000_000, 5);
            answer.gpu_times_count = 2;
        }
        answer
    });
    run_against_a_stand_in_parent(
        &engine,
        &format!(
            r#"{DECLARE_A_DRAW_THROUGH_A_TRANSIENT}
with program.frame() as first:
    pass
assert first.parent_decode_ms == 0.25, first.parent_decode_ms
assert abs(first.parent_other_ms - 0.25) < 1e-9, first.parent_other_ms
assert first.wire_ms is not None and first.wire_ms > -4.0, first.wire_ms
assert first.building_ms is not None and first.building_ms >= 0.0, first.building_ms
assert first.sent_ns is not None and first.returned_ns >= first.sent_ns, (first.sent_ns, first.returned_ns)
assert first.bytes_of_the_requests_the_engine_read_from_this_helper == 512
assert (first.host_waits_on_gpu_work_ms, first.frames_in_flight) == (1.5, 2)
assert first.host_waits_on_gpu_work_in_the_submission_ms == 0.5
with program.frame() as second:
    pass
(times,) = second.gpu_times_of_completed_ticks
assert (times.tick, times.gpu_time_of_each_pass, times.gpu_execution_ms) == (1, [("lit", 2.0)], 3.0), (
    times.tick, times.gpu_time_of_each_pass, times.gpu_execution_ms
)
assert times.passes_without_a_time == 5, times.passes_without_a_time
"#
        ),
    );
}

/// A frame the engine refuses for a texture it could not hold raises
/// `FrameProgramRefused` naming the texture, its `refused_resource` the name
/// the declaration gave it and its `reason` the refusal without the
/// program's name; a refusal naming no resource names none.
///
/// Red with the engine's resource-not-held refusal unknown to the helper.
#[test]
fn a_frame_whose_texture_the_engine_could_not_hold_raises_naming_it() {
    let engine = StandInEngine::answering(|delta| {
        let answer = answered(delta, FrameProgramTickOutcome::Refused);
        if delta.tick == 1 {
            answer.refusing(FrameProgramTickRefusal::ResourceNotHeld, None, Some(0))
        } else {
            answer.refusing(FrameProgramTickRefusal::RunRefused, Some(0), None)
        }
    });
    run_against_a_stand_in_parent(
        &engine,
        &format!(
            r#"{DECLARE_A_DRAW_THROUGH_A_TRANSIENT}
def run_a_frame():
    with program.frame():
        pass
not_held = raised(run_a_frame)
assert isinstance(not_held, FrameProgramRefused), repr(not_held)
assert not_held.refused_resource == "light", not_held.refused_resource
assert not_held.reason == "tick 1 was refused: the engine could not hold the transient `light`; the engine's log names why", not_held.reason
assert str(not_held) == 'frame program "blur": ' + not_held.reason, str(not_held)
run_refused = raised(run_a_frame)
assert run_refused.refused_resource is None, run_refused.refused_resource
"#
        ),
    );
}

/// A frame refused where the engine copies an import's frame ahead of the
/// passes says which import.
///
/// Red with the import left out of the message: it names "a pass".
#[test]
fn a_frame_refused_for_the_copy_of_an_import_names_the_import() {
    let engine = StandInEngine::answering(|delta| {
        answered(delta, FrameProgramTickOutcome::Refused).refusing(
            FrameProgramTickRefusal::RunRefused,
            None,
            Some(0),
        )
    });
    run_against_a_stand_in_parent(
        &engine,
        r#"
replies.append(retained(epoch=3, arena_bytes=0, slots=[], imports=[0]))
with program.declare() as declaration:
    camera = declaration.imported("camera", "pixel_buffer", "rgba32")
    declaration.copy(camera, "camera-picture")
def run_a_frame():
    with program.frame():
        pass
refused = raised(run_a_frame)
assert isinstance(refused, FrameProgramRefused), repr(refused)
assert "could not copy the frame imported for" in refused.reason, refused.reason
assert "camera" in refused.reason, refused.reason
"#,
    );
}

/// The textures the engine holds for a declaration are its first resources,
/// in the order declared, whatever order its passes name them in, so the
/// engine holds them in that order; every other surface follows in the
/// order first named.
///
/// Red with every resource numbered in the order the passes first name it:
/// the target the first draw names comes first.
#[test]
fn the_textures_the_engine_holds_are_numbered_first_in_the_order_declared() {
    let engine = StandInEngine::answering_each(FrameProgramTickOutcome::Submitted);
    run_against_a_stand_in_parent(
        &engine,
        r#"
replies.append(retained(epoch=1, arena_bytes=0, slots=[]))
with program.declare(extent=(8, 8)) as declaration:
    first = declaration.transient_of_the_extent("first", "rgba16_float", ["render_attachment", "texture_binding"])
    second = declaration.transient_of_the_extent("second", "rgba16_float", ["render_attachment", "texture_binding"])
    declaration.draw(paint, bindings={}, color_targets=["target"], extent=(8, 8), vertex_count=3, push_constants=bytes(16))
    declaration.draw(paint, bindings={}, color_targets=[second], extent=declaration.of_the_extent(), vertex_count=3, push_constants=bytes(16))
    declaration.draw(paint, bindings={}, color_targets=[first], extent=declaration.of_the_extent(), vertex_count=3, push_constants=bytes(16))
(declared,) = sent
named = [resource["transient"]["name"] if "transient" in resource else resource["surface_id"] for resource in declared["resources"]]
assert named == ["first", "second", "target"], declared["resources"]
"#,
    );
}
