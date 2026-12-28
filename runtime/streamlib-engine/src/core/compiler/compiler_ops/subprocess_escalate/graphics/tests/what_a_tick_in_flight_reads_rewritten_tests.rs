// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a tick of a retained frame program reads, changed by its helper while
//! the tick is still on the GPU: the tick draws what it was handed, and the
//! next draws the change. The program declared again with other textures, a
//! vertex buffer refilled, and a texture's pixels written.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::a_picture_handed_off_at_its_submit_tests::picture_whose_writes_signal;
use super::a_retained_program_s_batches_tests::{GpuHeldBack, read_until_no_list_runs};
use super::concurrent_helper_draw_batch_tests::wait_until;
use super::geometry_buffer_draw_tests::{
    LEFT_HALF_QUAD_INDICES, corner_bytes, index_bytes, register_position_attribute_kernel,
};
use super::retained_frame_program_under_test::{
    BLUE, BLUE_RGBA, GREEN, HelperDeclaringPrograms, MAGENTA_RGBA, RED_RGBA, YELLOW_RGBA,
    a_delta_of, a_draw, a_draw_pass, a_drawn_sampled_and_copied_shape, a_fixed_square, a_program,
    a_registered_texture, a_surface, paint_once,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::handle_lifecycle::{
    HelperBuffersReadOrWritten, MOST_BYTES_OF_REFILLS_IN_FLIGHT, MOST_REFILLS_IN_FLIGHT,
};
use crate::core::compiler::compiler_ops::subprocess_escalate::{
    ESCALATE_REQUEST_RPC, process_bridge_message,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestDrawPassIndexBuffer, EscalateRequestDrawPassVertexBuffer,
    EscalateRequestFrameProgramResource, EscalateRequestRunCpuReadbackCopy,
    EscalateRequestRunCpuReadbackCopyDirection, EscalateRequestTextureHeldByTheEngine,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::EscalateResponseFrameProgramRetained;
use crate::core::context::SurfaceExportStagingResidency;
use crate::iceoryx2::FrameProgramTickOutcome;

const SIDE: u32 = 64;

/// How long a wait on the GPU is kept waiting once it is seen to begin.
const HELD_WAITING_FOR: Duration = Duration::from_millis(40);

/// Run tick `tick` of `kept`, which must be answered at its submit.
#[track_caller]
fn tick_answered_at_its_submit(
    helper: &HelperDeclaringPrograms,
    kept: &EscalateResponseFrameProgramRetained,
    tick: u64,
) {
    assert_eq!(
        helper.tick_ran(&a_delta_of(kept, tick)).outcome(),
        Some(FrameProgramTickOutcome::Submitted),
        "tick {tick} is answered at its submit"
    );
}

/// The program `two layers` painting `color` into a transient of `side`² the
/// engine holds, and the transient inverted into `target`.
fn painted_through_a_transient(
    helper: &HelperDeclaringPrograms,
    side: u32,
    color: [f32; 4],
    target: &str,
) -> EscalateResponseFrameProgramRetained {
    helper.declare_ok(a_program(
        "two layers",
        vec![
            EscalateRequestFrameProgramResource::Transient(EscalateRequestTextureHeldByTheEngine {
                name: "under".to_string(),
                shape: a_drawn_sampled_and_copied_shape(a_fixed_square(side)),
            }),
            a_surface(target),
        ],
        vec![
            a_draw_pass(a_draw(
                &helper.paint,
                0,
                None,
                Some(color),
                a_fixed_square(side),
            )),
            a_draw_pass(a_draw(
                &helper.invert,
                1,
                Some(0),
                None,
                a_fixed_square(SIDE),
            )),
        ],
        Vec::new(),
    ))
}

/// A program declared again with its transient at another size while a tick of
/// the declaration before is held back on the GPU waits for the GPU to make its
/// textures, so the earlier tick completes before its transient is let go of,
/// and both ticks draw their own.
///
/// Red with the wait after an acquisition left out, as the new declaration runs
/// while the earlier tick is held back.
#[test]
fn a_program_declared_again_beside_a_tick_in_flight_leaves_that_tick_its_textures() {
    let helper = HelperDeclaringPrograms::of_the_node("declared_again_in_flight");
    let _pictures = ["declared-first", "declared-again"]
        .map(|surface_id| picture_whose_writes_signal(&helper.sandbox, surface_id));
    let first = painted_through_a_transient(&helper, SIDE, GREEN, "declared-first");

    let held_back = GpuHeldBack::holding_the_next_list_of(&helper);
    let again = std::thread::scope(|scope| {
        // Dropped before the scope joins the thread, a panic included.
        let gpu_held = held_back.guard();
        tick_answered_at_its_submit(&helper, &first, 1);
        let declared_and_run = scope.spawn(|| {
            let again = painted_through_a_transient(&helper, SIDE * 2, BLUE, "declared-again");
            tick_answered_at_its_submit(&helper, &again, 2);
            again
        });
        std::thread::sleep(HELD_WAITING_FOR);
        let waited = !declared_and_run.is_finished();
        gpu_held.let_go();
        let again = declared_and_run.join().expect("the new declaration runs");
        assert!(
            waited,
            "the textures the new declaration holds are made once the GPU is idle"
        );
        again
    });
    read_until_no_list_runs(&helper);

    assert_ne!(first.epoch, again.epoch);
    helper.assert_every_pixel_of_is(
        "declared-first",
        MAGENTA_RGBA,
        "the tick in flight draws through the transient of its own declaration",
    );
    helper.assert_every_pixel_of_is(
        "declared-again",
        YELLOW_RGBA,
        "the tick of the new declaration draws through its own",
    );
}

/// A vertex buffer refilled while a tick drawing from it is held back on the
/// GPU is answered at once: the tick draws the corners it was submitted with,
/// and the next the new ones.
///
/// Red with the refill waiting for the tick, as it is never answered while the
/// tick is held back.
#[test]
fn a_vertex_buffer_refilled_beside_a_tick_in_flight_is_submitted_behind_it() {
    a_vertex_buffer_refilled_beside_a_tick_in_flight(
        "refilled_in_flight",
        corner_bytes().len(),
        false,
    );
}

/// A refill of more bytes than a helper's refills may hold staged at once waits
/// for the tick, and the next tick carries the wait.
///
/// Red with such a refill let through at once, and with a request's handling on
/// the bridge not counted, as the next tick carries no wait.
#[test]
fn a_refill_past_what_may_be_staged_at_once_waits_for_the_tick_in_flight() {
    a_vertex_buffer_refilled_beside_a_tick_in_flight(
        "refilled_past_the_most",
        MOST_BYTES_OF_REFILLS_IN_FLIGHT as usize + 4,
        true,
    );
}

/// Refills of a few bytes each are bounded by how many are in flight, and those
/// seen complete are forgotten.
#[test]
fn no_more_refills_are_in_flight_than_the_most_however_few_their_bytes() {
    let mut buffers = HelperBuffersReadOrWritten::default();
    for refill in 0..MOST_REFILLS_IN_FLIGHT {
        assert!(
            buffers.a_refill_fits_beside_those_in_flight(4, |_| false),
            "refill {refill} fits"
        );
        buffers.note_a_refill_in_flight(Default::default(), 4);
    }
    assert!(!buffers.a_refill_fits_beside_those_in_flight(4, |_| false));
    assert!(buffers.a_refill_fits_beside_those_in_flight(4, |_| true));
}

/// A helper that refills a buffer over and over and draws nothing holds the
/// staging of the last refill alone once those before it completed.
///
/// Red with a refill letting go of nothing, as every staging stays held.
#[test]
fn refills_beside_no_draw_let_go_of_the_stagings_of_those_completed() {
    let helper = HelperDeclaringPrograms::of_the_node("refilled_and_never_drawn");
    let vertices = create_geometry_buffer_or_panic(
        &helper.sandbox,
        &helper.registry,
        &corner_bytes(),
        vec![EscalateGeometryBufferUsage::Vertex],
    );
    let staged = staged_in_a_pixel_buffer(&helper.sandbox, &helper.registry, &corner_bytes());
    let host = helper.sandbox.host_inner();
    host.let_go_of_pass_list_holds_whose_submission_completed();
    let held_before = host.pass_list_holds_awaiting_their_submissions();
    for refill in 0..4 {
        let answer = answered(
            &helper.sandbox,
            &helper.registry,
            EscalateRequest::RefillGeometryBuffer(EscalateRequestRefillGeometryBuffer {
                request_id: format!("refill-{refill}"),
                surface_id: vertices.clone(),
                staging_surface_id: staged.clone(),
                byte_offset: "0".to_string(),
                byte_count: corner_bytes().len().to_string(),
            }),
        );
        assert!(matches!(answer, EscalateResponse::Ok(_)), "{answer:?}");
        assert_eq!(
            host.pass_list_holds_awaiting_their_submissions(),
            held_before + 1,
            "refill {refill} is the one staging held"
        );
        host.wait_device_idle().expect("the refill completes");
    }
}

/// Refill all `byte_count` bytes of a vertex buffer, the corners of a quad at
/// its start, beside a tick of `node` drawing from it, `waits` saying whether
/// the refill is answered only once the tick has run.
fn a_vertex_buffer_refilled_beside_a_tick_in_flight(node: &str, byte_count: usize, waits: bool) {
    let helper = HelperDeclaringPrograms::of_the_node(node);
    let _picture = picture_whose_writes_signal(&helper.sandbox, "refilled-in-flight");
    let kernel = register_position_attribute_kernel(&helper.sandbox, &helper.registry);
    let mut corners = corner_bytes();
    corners.resize(byte_count, 0);
    let vertices = create_geometry_buffer_or_panic(
        &helper.sandbox,
        &helper.registry,
        &corners,
        vec![EscalateGeometryBufferUsage::Vertex],
    );
    let indices = create_geometry_buffer_or_panic(
        &helper.sandbox,
        &helper.registry,
        &index_bytes(&LEFT_HALF_QUAD_INDICES),
        vec![EscalateGeometryBufferUsage::Index],
    );
    let mut quad = a_draw(&kernel, 0, None, None, a_fixed_square(SIDE));
    quad.vertex_buffers = vec![EscalateRequestDrawPassVertexBuffer {
        binding: 0,
        offset: "0".to_string(),
        resource: 1,
    }];
    quad.index_buffer = Some(EscalateRequestDrawPassIndexBuffer {
        index_type: EscalateRequestDrawPassIndexType::Uint16,
        offset: "0".to_string(),
        resource: 2,
    });
    quad.draw.kind = EscalateRequestDrawPassDrawKind::DrawIndexed;
    quad.draw.vertex_count = 0;
    quad.draw.index_count = LEFT_HALF_QUAD_INDICES.len() as u32;
    let kept = helper.declare_ok(a_program(
        "a quad",
        vec![
            a_surface("refilled-in-flight"),
            a_surface(&vertices),
            a_surface(&indices),
        ],
        vec![a_draw_pass(quad)],
        Vec::new(),
    ));
    let pixels_on_each_side = || {
        let pixels = helper.pixels_of("refilled-in-flight");
        let row = &pixels[..SIDE as usize * 4];
        [row[..4].to_vec(), row[row.len() - 4..].to_vec()]
    };
    let collapsed_corners = vec![0u8; byte_count];
    // Made before the GPU is held back, as the engine waits for it to go idle
    // after any acquisition.
    let staged = staged_in_a_pixel_buffer(&helper.sandbox, &helper.registry, &collapsed_corners);
    let mut refill_message = serde_json::to_value(EscalateRequest::RefillGeometryBuffer(
        EscalateRequestRefillGeometryBuffer {
            request_id: "refill-beside-a-tick".to_string(),
            surface_id: vertices.clone(),
            staging_surface_id: staged,
            byte_offset: "0".to_string(),
            byte_count: collapsed_corners.len().to_string(),
        },
    ))
    .expect("the request encodes");
    refill_message["rpc"] = ESCALATE_REQUEST_RPC.into();

    let held_back = GpuHeldBack::holding_the_next_list_of(&helper);
    std::thread::scope(|scope| {
        // Dropped before the scope joins the thread, a panic included.
        let gpu_held = held_back.guard();
        tick_answered_at_its_submit(&helper, &kept, 1);
        let rewrites_waiting = || {
            helper
                .registry
                .rewrites_waiting_for_a_submission_reading_the_buffers()
        };
        let waiting_before = rewrites_waiting();
        let refill = scope.spawn(|| {
            process_bridge_message(
                &helper.sandbox,
                &helper.registry,
                &WhatAHelperPlacedNodeReaches::default(),
                &refill_message,
            )
        });
        if waits {
            wait_until(
                || rewrites_waiting() > waiting_before,
                "the refill never went to wait for the tick reading the buffer",
            );
            std::thread::sleep(HELD_WAITING_FOR);
            assert!(
                !refill.is_finished(),
                "the refill waits while the tick runs"
            );
        } else {
            wait_until(
                || refill.is_finished(),
                "the refill is never answered while the tick runs",
            );
        }
        gpu_held.let_go();
        let refilled = refill
            .join()
            .expect("the refill's thread ends")
            .expect("the refill is answered");
        assert_eq!(refilled["result"], "ok", "{refilled}");
    });
    read_until_no_list_runs(&helper);
    assert_eq!(
        pixels_on_each_side(),
        [RED_RGBA.to_vec(), TRANSPARENT_BLACK_RGBA.to_vec()],
        "the tick in flight draws the left half, as its corners were"
    );

    let next = helper.tick_ran(&a_delta_of(&kept, 2));
    read_until_no_list_runs(&helper);
    if waits {
        assert!(
            u128::from(next.host_waits_on_gpu_work_ns) >= HELD_WAITING_FOR.as_nanos() / 2,
            "the next tick carries the refill's wait: {} ns",
            next.host_waits_on_gpu_work_ns
        );
    }
    assert_eq!(
        pixels_on_each_side(),
        [
            TRANSPARENT_BLACK_RGBA.to_vec(),
            TRANSPARENT_BLACK_RGBA.to_vec()
        ],
        "the next tick draws the corners refilled, which cover nothing"
    );
}

/// A texture's pixels written from the CPU while a tick sampling it is held
/// back on the GPU land after the tick read it: the tick draws the pixels
/// before, the next the pixels written.
///
/// Red with the write answered before its copy is submitted, as the next tick
/// draws the pixels before.
#[test]
fn a_texture_written_beside_a_tick_in_flight_is_read_as_it_was() {
    let helper = HelperDeclaringPrograms::of_the_node("written_in_flight");
    let _pictures = ["written-beside", "written-before"]
        .map(|surface_id| picture_whose_writes_signal(&helper.sandbox, surface_id));
    let _texels = a_registered_texture(&helper.sandbox, "texels", SIDE);
    paint_once(&helper, a_surface("texels"), GREEN, SIDE);
    let inverting_into = |name: &str, target: &str| {
        helper.declare_ok(a_program(
            name,
            vec![a_surface("texels"), a_surface(target)],
            vec![a_draw_pass(a_draw(
                &helper.invert,
                1,
                Some(0),
                None,
                a_fixed_square(SIDE),
            ))],
            Vec::new(),
        ))
    };
    let beside = inverting_into("beside the write", "written-beside");
    let after = inverting_into("after the write", "written-before");
    let staging = helper
        .sandbox
        .host_inner()
        .surface_export_staging("texels", SurfaceExportStagingResidency::HostVisible)
        .expect("the staging a CPU write goes through");
    let mapped = staging
        .staging_buffer()
        .expect("a buffer staging")
        .mapped_ptr();
    let blue: Vec<u8> = BLUE_RGBA
        .into_iter()
        .cycle()
        .take(staging.staging_byte_size() as usize)
        .collect();
    // SAFETY: the staging is mapped for its whole size, and no copy reads it
    // until the write below is asked for.
    unsafe { std::ptr::copy_nonoverlapping(blue.as_ptr(), mapped, blue.len()) };

    let host_device = Arc::clone(&helper.sandbox.host_inner().device().inner);
    let held_back = GpuHeldBack::holding_the_next_list_of(&helper);
    std::thread::scope(|scope| {
        // Dropped before the scope joins the thread, a panic included.
        let gpu_held = held_back.guard();
        tick_answered_at_its_submit(&helper, &beside, 1);
        let submissions_before = host_device.queue_submission_count();
        let write = scope.spawn(|| {
            answered(
                &helper.sandbox,
                &helper.registry,
                EscalateRequest::RunCpuReadbackCopy(EscalateRequestRunCpuReadbackCopy {
                    request_id: "write-beside-a-tick".to_string(),
                    surface_id: "texels".to_string(),
                    direction: EscalateRequestRunCpuReadbackCopyDirection::WholeBufferToImage,
                }),
            )
        });
        // Let go only once the copy is queued behind the tick, or the write
        // waits for the tick before it submits one.
        let since = Instant::now();
        while host_device.queue_submission_count() == submissions_before
            && since.elapsed() < Duration::from_millis(500)
        {
            std::thread::sleep(Duration::from_millis(1));
        }
        std::thread::sleep(Duration::from_millis(20));
        gpu_held.let_go();
        let written = write.join().expect("the write is answered");
        assert!(matches!(written, EscalateResponse::Ok(_)), "{written:?}");
    });
    tick_answered_at_its_submit(&helper, &after, 2);
    read_until_no_list_runs(&helper);

    helper.assert_every_pixel_of_is(
        "written-beside",
        MAGENTA_RGBA,
        "the tick in flight reads the green from before the write",
    );
    helper.assert_every_pixel_of_is(
        "written-before",
        YELLOW_RGBA,
        "the next tick reads the blue written",
    );
}
