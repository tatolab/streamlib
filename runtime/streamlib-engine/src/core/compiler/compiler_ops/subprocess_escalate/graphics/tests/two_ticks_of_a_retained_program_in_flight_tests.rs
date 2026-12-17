// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Two ticks of one retained frame program on the GPU at once: each is
//! answered at its submit, and each draws from its own values and the
//! history the tick before it wrote, though the later tick was prepared
//! before the GPU ran the earlier one.

use super::a_picture_handed_off_at_its_submit_tests::picture_whose_writes_signal;
use super::a_resolved_list_runs_ticks_with_new_values_tests::PAINT_THE_UNIFORM_COLOR_FRAGMENT_SLANG;
use super::a_retained_program_s_batches_tests::{GpuHeldBack, read_until_no_list_runs};
use super::retained_frame_program_under_test::{
    BLUE, CYAN_RGBA, GREEN, GREEN_RGBA, HelperDeclaringPrograms, MAGENTA_RGBA, RED, WHITE_RGBA,
    YELLOW_RGBA, a_delta_of, a_draw, a_draw_pass, a_drawn_sampled_and_copied_shape, a_fixed_square,
    a_program, a_surface, enabled_by, taking_its_color_per_frame, with_the_color,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestFrameProgramResource, EscalateRequestHistoryView,
    EscalateRequestHistoryWhenNeverWritten, EscalateRequestPass,
    EscalateRequestPerFrameUniformBuffer, EscalateRequestTemporalHistoryView,
    EscalateRequestUniformBufferPatchedAt, PerFrameValueNumber,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseFrameProgramRetained, EscalateResponseFrameProgramSlotKind,
};
use crate::iceoryx2::{FrameProgramDelta, FrameProgramPassEnableBits, FrameProgramTickOutcome};

const SIDE: u32 = 64;

/// The place of the pass painting the trail's current view.
const PAINT_THE_TRAIL: u32 = 2;

/// The surface each part's tick paints the trail's previous view into,
/// inverted, and the one it paints its patched color into.
const SEEN: [&str; 2] = ["in-flight-seen-first", "in-flight-seen-second"];
const PATCHED: [&str; 2] = ["in-flight-patched-first", "in-flight-patched-second"];

/// A view of the `SIDE`² temporal history `trail`, its previous view cleared
/// to red where never written.
fn the_trail(view: EscalateRequestHistoryView) -> EscalateRequestFrameProgramResource {
    EscalateRequestFrameProgramResource::History(EscalateRequestTemporalHistoryView {
        name: "trail".to_string(),
        shape: a_drawn_sampled_and_copied_shape(a_fixed_square(SIDE)),
        view,
    })
}

/// A kernel painting its uniform buffer's color, with a descriptor set for
/// each of its two draws of both ticks, so the later tick never waits for one
/// the earlier still draws through.
fn a_paint_kernel_with_a_slot_for_every_draw_of_both_ticks(
    helper: &HelperDeclaringPrograms,
) -> String {
    let mut registration = register_from_slang(
        "in-flight-paint-uniform-color",
        PAINT_THE_UNIFORM_COLOR_FRAGMENT_SLANG,
    );
    registration.descriptor_sets_in_flight = 4;
    register_graphics_kernel_or_panic(&helper.sandbox, &helper.registry, registration).handle_id
}

/// The trail's previous view painted inverted into `target`, run by
/// `enable_bit`.
fn the_previous_trail_inverted_into(
    helper: &HelperDeclaringPrograms,
    target: u32,
    enable_bit: u32,
) -> EscalateRequestPass {
    a_draw_pass(enabled_by(
        a_draw(&helper.invert, target, Some(0), None, a_fixed_square(SIDE)),
        enable_bit,
    ))
}

/// Green painted into `target` with its red and blue patched each frame,
/// run by `enable_bit`.
fn a_patched_green(
    helper: &HelperDeclaringPrograms,
    target: u32,
    enable_bit: u32,
) -> EscalateRequestPass {
    let mut draw = a_draw(
        &helper.paint,
        target,
        None,
        Some(GREEN),
        a_fixed_square(SIDE),
    );
    draw.slots.uniform_buffers = vec![EscalateRequestPerFrameUniformBuffer {
        name: "shade".to_string(),
        per_frame_value_number: PerFrameValueNumber(1),
        patched_at_offsets: Some(EscalateRequestUniformBufferPatchedAt {
            offsets: vec![0, 8],
            bytes: 4,
        }),
    }];
    a_draw_pass(enabled_by(draw, enable_bit))
}

/// The delta of tick `tick`, painting the trail `color` and, into the two
/// surfaces of part `part`, the trail's previous view inverted and green with
/// `channel` as its red and blue.
fn a_delta_taking_part(
    kept: &EscalateResponseFrameProgramRetained,
    tick: u64,
    part: usize,
    color: [f32; 4],
    channel: f32,
) -> Box<FrameProgramDelta> {
    let mut delta = a_delta_of(kept, tick);
    delta.frame_number = tick;
    delta.pass_enabled = FrameProgramPassEnableBits::NONE;
    delta.pass_enabled.enable(part as u32);
    with_the_color(&mut delta, kept, PAINT_THE_TRAIL, color);
    for slot in kept.slots.iter().filter(|slot| {
        slot.pass > PAINT_THE_TRAIL
            && slot.kind == EscalateResponseFrameProgramSlotKind::UniformBuffer
    }) {
        let offset = slot.offset as usize;
        delta.arena[offset..offset + 4].copy_from_slice(&channel.to_le_bytes());
    }
    delta
}

/// With the GPU held back, two ticks of a program are both answered at their
/// submit. Once it is let go, each tick's surfaces hold that tick's patched
/// color, and the trail as the tick before it painted it.
///
/// Red with a tick's values kept once per program: both ticks draw the later
/// tick's, as the GPU reads them only once both were submitted.
#[test]
fn two_ticks_in_flight_each_draw_their_own_values_and_the_history_before_them() {
    let helper = {
        let mut helper = HelperDeclaringPrograms::of_the_node("two_in_flight");
        helper.paint = a_paint_kernel_with_a_slot_for_every_draw_of_both_ticks(&helper);
        helper
    };
    let _surfaces = [SEEN[0], SEEN[1], PATCHED[0], PATCHED[1]]
        .map(|surface_id| picture_whose_writes_signal(&helper.sandbox, surface_id));
    let kept = helper.declare_ok(a_program(
        "two in flight",
        vec![
            the_trail(EscalateRequestHistoryView::Previous {
                when_never_written: Some(EscalateRequestHistoryWhenNeverWritten::Clear(
                    RED.to_vec(),
                )),
            }),
            the_trail(EscalateRequestHistoryView::Current),
            a_surface(SEEN[0]),
            a_surface(SEEN[1]),
            a_surface(PATCHED[0]),
            a_surface(PATCHED[1]),
        ],
        vec![
            the_previous_trail_inverted_into(&helper, 2, 0),
            the_previous_trail_inverted_into(&helper, 3, 1),
            a_draw_pass(taking_its_color_per_frame(a_draw(
                &helper.paint,
                1,
                None,
                Some(GREEN),
                a_fixed_square(SIDE),
            ))),
            a_patched_green(&helper, 4, 0),
            a_patched_green(&helper, 5, 1),
        ],
        Vec::new(),
    ));

    let held_back = GpuHeldBack::holding_the_next_list_of(&helper);
    let mut gpu_held = held_back.guard();
    for (tick, part, color, channel) in [(1, 0, GREEN, 1.0), (2, 1, BLUE, 0.0)] {
        let answered = helper.tick_ran(&a_delta_taking_part(&kept, tick, part, color, channel));
        assert_eq!(
            answered.outcome(),
            Some(FrameProgramTickOutcome::Submitted),
            "tick {tick} is answered while the GPU is held back"
        );
        assert_eq!(
            u64::from(answered.frames_in_flight),
            tick,
            "the node's frames on the GPU are named as each is answered"
        );
    }
    assert_eq!(
        helper
            .registry
            .pass_lists_of_the_helper()
            .batches_still_running(),
        2,
        "both ticks are on the GPU at once"
    );
    gpu_held.let_go();
    read_until_no_list_runs(&helper);

    helper.assert_every_pixel_of_is(
        SEEN[0],
        CYAN_RGBA,
        "the first tick reads the fallback of a trail never written",
    );
    helper.assert_every_pixel_of_is(
        SEEN[1],
        MAGENTA_RGBA,
        "the second tick reads the green the first painted, not its own blue",
    );
    helper.assert_every_pixel_of_is(
        PATCHED[0],
        WHITE_RGBA,
        "the first tick draws the value it was handed",
    );
    helper.assert_every_pixel_of_is(
        PATCHED[1],
        GREEN_RGBA,
        "the second tick draws the value it was handed",
    );

    let _ = helper.tick_ran(&a_delta_taking_part(&kept, 3, 0, RED, 0.0));
    read_until_no_list_runs(&helper);
    helper.assert_every_pixel_of_is(
        SEEN[0],
        YELLOW_RGBA,
        "the third tick reads the blue the second painted",
    );
}

/// A wait on the GPU's work made handling another of the helper's requests is
/// carried by the next tick that runs, once, though no tick itself waited.
///
/// Red with only a tick's own submission timed: the wait is named nowhere.
#[test]
fn a_wait_outside_a_tick_is_carried_once_by_the_next_tick_that_runs() {
    const WAITED: std::time::Duration = std::time::Duration::from_millis(200);
    let helper = HelperDeclaringPrograms::of_the_node("waits_counted");
    let _picture = picture_whose_writes_signal(&helper.sandbox, "waits-counted");
    let kept = helper.declare_ok(a_program(
        "waits counted",
        vec![a_surface("waits-counted")],
        vec![a_draw_pass(a_draw(
            &helper.paint,
            0,
            None,
            Some(GREEN),
            a_fixed_square(SIDE),
        ))],
        Vec::new(),
    ));
    let waited_ns_of = |tick| {
        let waited_ns = helper
            .tick_ran(&a_delta_of(&kept, tick))
            .host_waits_on_gpu_work_ns;
        read_until_no_list_runs(&helper);
        u128::from(waited_ns)
    };

    let _ = waited_ns_of(1);
    let never_signaled = crate::vulkan::rhi::HostVulkanTimelineSemaphore::new(
        helper.sandbox.host_inner().device().inner.device(),
        0,
    )
    .expect("a timeline");
    helper
        .registry
        .counting_its_host_waits_on_gpu_work(|| never_signaled.wait(1, WAITED.as_nanos() as u64))
        .expect_err("nothing signals the timeline, so the wait lasts as long as it may");

    let carried = waited_ns_of(2);
    assert!(
        carried >= WAITED.as_nanos(),
        "the next tick carries the wait: {carried} ns"
    );
    let after = waited_ns_of(3);
    assert!(
        after < WAITED.as_nanos() / 2,
        "the wait is carried once: {after} ns"
    );
}
