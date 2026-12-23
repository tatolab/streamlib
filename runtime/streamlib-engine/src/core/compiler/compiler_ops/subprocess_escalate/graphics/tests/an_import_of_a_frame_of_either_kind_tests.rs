// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One import of a retained program takes a pixel buffer in one frame and a
//! texture in the next: a pixel buffer a slot of a texture samples is copied,
//! inside the tick, into a texture the passes read in its place, and is
//! claimed against its producer's reuse until that tick completes.

use super::super::super::pass_lists::tick_test_hooks;
use super::a_picture_handed_off_at_its_submit_tests::{
    a_square_picture_whose_writes_signal, picture_whose_writes_signal,
};
use super::a_retained_program_s_batches_tests::{GpuHeldBack, read_until_no_list_runs};
use super::a_tick_answered_before_its_submission_tests::tick_with_the_rest_held;
use super::frame_programs_on_the_beat_compiled_at_one_point_tests::{
    MemberOnTheBeat, ProjectWithNodesOnTheBeat, a_helper_and_its_worker, assert_it_ran,
    send_on_a_thread,
};
use super::retained_frame_program_under_test::{
    BLUE_RGBA, CYAN_RGBA, GREEN_RGBA, HelperDeclaringPrograms, MAGENTA_RGBA, RED, RED_RGBA,
    YELLOW_RGBA, a_copy, a_delta_of, a_draw, a_draw_pass, a_fixed_square, a_program,
    a_registered_texture, a_surface, an_imported_texture_created_for, generation_of, importing,
    paint_once, refusal_of,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_sandbox_test_fixture::a_gpu;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestExportedTexture, EscalateRequestFrameProgramResource,
    EscalateRequestImportedKind, EscalateRequestImportedPerFrame,
    EscalateRequestTextureShapeDeclared,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::EscalateResponseFrameProgramRetained;
use crate::core::context::NodeOutputPixelBufferPoolOfOneNativeNode;
use crate::core::rhi::PixelBuffer;
use crate::core::test_support::LiveSurfaceShareServiceForATest;
use crate::iceoryx2::{
    FRAME_PROGRAM_ANSWER_NAMES_NONE, FrameProgramDelta, FrameProgramDeltaImportedSlot,
    FrameProgramTickOutcome, FrameProgramTickRefusal, GpuPoolSlotFrameDescriptorBody,
};

const SIDE: u32 = 64;

/// More hand-outs than the node's pool holds slots: a slot free to be handed
/// out again is among them.
const HAND_OUTS_PAST_EVERY_SLOT: usize = 12;

/// A helper, a node output pool of pixel buffers beside it, and the service its
/// slots lease their claim-table rows from.
struct AReaderBesideANodeHandingOnPixelBuffers {
    handing_on_pixel_buffers: NodeOutputPixelBufferPoolOfOneNativeNode,
    helper: HelperDeclaringPrograms,
    _live_service: LiveSurfaceShareServiceForATest,
}

impl AReaderBesideANodeHandingOnPixelBuffers {
    fn of_the_node(node: &str) -> Self {
        Self::whose_reader_is(HelperDeclaringPrograms::of_the_node_over(
            node,
            GpuContextLimitedAccess::new(a_gpu()),
        ))
    }

    /// `helper`, with the node and the service beside it.
    fn whose_reader_is(helper: HelperDeclaringPrograms) -> Self {
        let gpu = helper.sandbox.host_inner();
        let live_service = LiveSurfaceShareServiceForATest::wired_into(gpu);
        let handing_on_pixel_buffers =
            gpu.create_node_output_pixel_buffer_pool_for_a_native_node("pixel-buffer-source");
        Self {
            handing_on_pixel_buffers,
            helper,
            _live_service: live_service,
        }
    }

    /// The next pixel buffer the node hands on, `SIDE`² with every pixel
    /// `rgba`, as an import names it.
    fn a_pixel_buffer_of(&mut self, rgba: [u8; 4]) -> FrameProgramDeltaImportedSlot {
        self.a_pixel_buffer_and_its_frame_of(rgba).0
    }

    /// [`Self::a_pixel_buffer_of`], its surface id and the pixel buffer itself.
    fn a_pixel_buffer_and_its_frame_of(
        &mut self,
        rgba: [u8; 4],
    ) -> (FrameProgramDeltaImportedSlot, String, PixelBuffer) {
        let frame = self
            .handing_on_pixel_buffers
            .acquire_the_next_output_pixel_buffer(SIDE, SIDE, PixelFormat::Rgba32)
            .expect("the node's next pixel buffer");
        frame
            .pixel_buffer
            .write_this_plane_from(0, &rgba.repeat((SIDE * SIDE) as usize))
            .expect("the pixel buffer is written through its mapping");
        let GpuPoolSlotFrameDescriptorBody {
            pool,
            slot,
            generation,
            ..
        } = frame
            .gpu_pool_slot_frame
            .expect("a frame of a pool whose slots lease claim-table rows names its row");
        (
            FrameProgramDeltaImportedSlot {
                pool,
                slot,
                ready_or_previous: 0,
                generation,
            },
            frame.published_frame_id.to_string(),
            frame.pixel_buffer,
        )
    }

    /// A red texture another node exported, to sample and to copy from, as an
    /// import names it.
    fn a_red_texture(&self) -> FrameProgramDeltaImportedSlot {
        let exported =
            EscalateRequestFrameProgramResource::Export(EscalateRequestExportedTexture {
                output_pool_key: "red-textures".to_string(),
                rotation_depth: 1,
                shape: EscalateRequestTextureShapeDeclared {
                    extent_rule: a_fixed_square(SIDE),
                    format: "rgba8_unorm".to_string(),
                    usage: vec![
                        "render_attachment".to_string(),
                        "texture_binding".to_string(),
                        "copy_src".to_string(),
                    ],
                },
            });
        let frame = paint_once(&self.helper, exported, RED, SIDE)
            .exported_frames
            .and_then(|mut frames| frames.pop())
            .and_then(|frame| frame.gpu_pool_slot_frame)
            .expect("a frame of a pool whose slots lease claim-table rows names its row");
        importing(&frame, generation_of(&frame))
    }

    /// A program inverting an imported rgba8 texture of at least `usage` into
    /// the texture registered as `seen`.
    fn a_program_inverting_an_import_into(
        &self,
        seen: &str,
        usage: &[&str],
    ) -> EscalateResponseFrameProgramRetained {
        self.helper.declare_ok(a_program(
            &format!("inverting into {seen}"),
            vec![
                an_imported_texture_created_for("rgba8_unorm", usage),
                a_surface(seen),
            ],
            vec![a_draw_pass(a_draw(
                &self.helper.invert,
                1,
                Some(0),
                None,
                a_fixed_square(SIDE),
            ))],
            Vec::new(),
        ))
    }
}

/// The delta of the tick `tick` of `program`, its one import naming `frame`.
fn a_delta_importing(
    program: &EscalateResponseFrameProgramRetained,
    tick: u64,
    frame: FrameProgramDeltaImportedSlot,
) -> Box<FrameProgramDelta> {
    let mut delta = a_delta_of(program, tick);
    delta.imported[0] = frame;
    delta
}

/// An import of a texture reads a pixel buffer in one frame, a texture in the
/// next and a pixel buffer again after it, each frame's own pixels, its
/// program declared once.
///
/// Red with a slot of a texture taking no pixel buffer: the first tick is
/// refused, its frame of another shape. Red with the copy at the head of the
/// tick left out: the first tick samples a texture nothing wrote.
#[test]
fn one_import_takes_a_pixel_buffer_in_one_frame_and_a_texture_in_the_next() {
    let mut reader = AReaderBesideANodeHandingOnPixelBuffers::of_the_node("either_kind_reader");
    let _seen = a_registered_texture(&reader.helper.sandbox, "either-kind-seen", SIDE);
    let program =
        reader.a_program_inverting_an_import_into("either-kind-seen", &["texture_binding"]);

    let green = reader.a_pixel_buffer_of(GREEN_RGBA);
    reader
        .helper
        .tick_ran(&a_delta_importing(&program, 1, green));
    reader.helper.assert_every_pixel_of_is(
        "either-kind-seen",
        MAGENTA_RGBA,
        "the pixel buffer's green, inverted",
    );

    let red = reader.a_red_texture();
    reader.helper.tick_ran(&a_delta_importing(&program, 2, red));
    reader.helper.assert_every_pixel_of_is(
        "either-kind-seen",
        CYAN_RGBA,
        "the texture's red, inverted",
    );

    let blue = reader.a_pixel_buffer_of(BLUE_RGBA);
    reader
        .helper
        .tick_ran(&a_delta_importing(&program, 3, blue));
    reader.helper.assert_every_pixel_of_is(
        "either-kind-seen",
        YELLOW_RGBA,
        "the next pixel buffer's blue, inverted",
    );
}

/// A pixel buffer one message brought is copied by the first tick naming it
/// alone. It is copied again after another frame, once another message brings it
/// again, as its producer rewrote it in place, once the helper wrote such a frame
/// itself, once native code let go of its raw handle, and in every tick where no
/// message brought it; every tick samples the pixels it should.
///
/// Red with each tick copying the frame it names: the second tick's answer
/// names a pixel buffer the GPU reads after it. Red with a copy known by its
/// frame alone: the sixth tick copies nothing, and samples what the pixel buffer
/// held before. Red with a raw handle let go of leaving the copy known: the
/// first tick after it samples what was there before the handle; and with a copy
/// made while the handle is held known, the tick after the second one does.
#[test]
fn a_pixel_buffer_is_copied_once_for_the_message_that_brought_it() {
    let mut reader = AReaderBesideANodeHandingOnPixelBuffers::of_the_node("slow_source_reader");
    let _seen = picture_whose_writes_signal(&reader.helper.sandbox, "slow-source-seen");
    let program =
        reader.a_program_inverting_an_import_into("slow-source-seen", &["texture_binding"]);
    let green = reader.a_pixel_buffer_of(GREEN_RGBA);
    let (rewritten, rewritten_surface_id, its_pixels) =
        reader.a_pixel_buffer_and_its_frame_of(BLUE_RGBA);
    let write_in_place = |rgba: [u8; 4]| {
        its_pixels
            .write_this_plane_from(0, &rgba.repeat((SIDE * SIDE) as usize))
            .expect("the pixel buffer is written again in place");
    };

    let mut tick = 0;
    let mut runs = |frame, (message, writes_of_the_helper), copied: &[u32], inverted| {
        tick += 1;
        let mut delta = a_delta_importing(&program, tick, frame);
        delta.message_that_brought_each_import[0] = message;
        delta.writes_of_brought_frames = writes_of_the_helper;
        let answered = reader.helper.tick_ran(&delta);
        assert_eq!(
            answered
                .resources_of_the_pixel_buffers_read_after_the_answer()
                .collect::<Vec<_>>(),
            copied,
            "the pixel buffers tick {tick} copies"
        );
        reader.helper.assert_every_pixel_of_is(
            "slow-source-seen",
            inverted,
            &format!("what tick {tick} names, inverted"),
        );
    };
    runs(green, (1, 0), &[0], MAGENTA_RGBA);
    runs(green, (1, 0), &[], MAGENTA_RGBA);
    runs(rewritten, (2, 0), &[0], YELLOW_RGBA);
    runs(green, (1, 0), &[0], MAGENTA_RGBA);
    runs(rewritten, (2, 0), &[0], YELLOW_RGBA);
    write_in_place(RED_RGBA);
    runs(rewritten, (3, 0), &[0], CYAN_RGBA);
    runs(rewritten, (3, 0), &[], CYAN_RGBA);
    runs(rewritten, (0, 0), &[0], CYAN_RGBA);
    runs(rewritten, (0, 0), &[0], CYAN_RGBA);

    runs(rewritten, (3, 0), &[0], CYAN_RGBA);
    write_in_place(BLUE_RGBA);
    runs(rewritten, (3, 1), &[0], YELLOW_RGBA);
    runs(rewritten, (3, 1), &[], YELLOW_RGBA);

    let held = || reader.helper.registry.hold_the_helper_buffers();
    held().note_a_pixel_buffer_handed_out_as_a_raw_handle(&rewritten_surface_id);
    write_in_place(RED_RGBA);
    held().forget_a_pixel_buffer_handed_out_as_a_raw_handle(&rewritten_surface_id);
    runs(rewritten, (3, 1), &[0], CYAN_RGBA);
    runs(rewritten, (3, 1), &[], CYAN_RGBA);
    held().note_a_pixel_buffer_handed_out_as_a_raw_handle(&rewritten_surface_id);
    runs(rewritten, (3, 1), &[0], CYAN_RGBA);
    write_in_place(BLUE_RGBA);
    held().forget_a_pixel_buffer_handed_out_as_a_raw_handle(&rewritten_surface_id);
    runs(rewritten, (3, 1), &[0], YELLOW_RGBA);
}

/// An import of a pixel buffer, which a pass copies from, reads a pixel buffer
/// in one frame and a texture in the next.
///
/// Red with a slot of a pixel buffer taking no texture: the second tick is
/// refused, its frame of another shape.
#[test]
fn an_import_of_a_pixel_buffer_takes_a_texture_in_the_next_frame() {
    let mut reader = AReaderBesideANodeHandingOnPixelBuffers::of_the_node("either_kind_copier");
    let _copied = a_registered_texture(&reader.helper.sandbox, "either-kind-copied", SIDE);
    let program = reader.helper.declare_ok(a_program(
        "copying either kind",
        vec![
            EscalateRequestFrameProgramResource::Imported(EscalateRequestImportedPerFrame {
                kind: EscalateRequestImportedKind::PixelBuffer,
                format: PixelFormat::Rgba32.wire_name().to_string(),
                usage: Vec::new(),
                shape: Vec::new(),
            }),
            a_surface("either-kind-copied"),
        ],
        vec![a_copy(0, 1, None)],
        Vec::new(),
    ));

    let green = reader.a_pixel_buffer_of(GREEN_RGBA);
    reader
        .helper
        .tick_ran(&a_delta_importing(&program, 1, green));
    reader.helper.assert_every_pixel_of_is(
        "either-kind-copied",
        GREEN_RGBA,
        "the pixel buffer's green",
    );
    let red = reader.a_red_texture();
    reader.helper.tick_ran(&a_delta_importing(&program, 2, red));
    reader
        .helper
        .assert_every_pixel_of_is("either-kind-copied", RED_RGBA, "the texture's red");
}

/// A pixel buffer named by an import of a texture that is stored to is refused
/// as of another shape: what a pass stored in a copy would reach no one.
///
/// Red with the import's usage unchecked: the tick runs.
#[test]
fn an_import_stored_to_takes_no_pixel_buffer() {
    let mut reader = AReaderBesideANodeHandingOnPixelBuffers::of_the_node("storing_reader");
    let _seen = a_registered_texture(&reader.helper.sandbox, "stored-to-seen", SIDE);
    let program = reader.a_program_inverting_an_import_into(
        "stored-to-seen",
        &["texture_binding", "storage_binding"],
    );
    let green = reader.a_pixel_buffer_of(GREEN_RGBA);
    let refused = reader.helper.tick(&a_delta_importing(&program, 1, green));
    assert_eq!(
        (refusal_of(&refused), refused.refused_subject),
        (
            Some(FrameProgramTickRefusal::ImportedFrameOfAnotherShape),
            0
        )
    );
}

/// A pixel buffer an import samples is answered for at the tick's submit,
/// named by its import's place, and its slot is not handed out again while the
/// GPU is held back from the tick, though its reader names another frame by
/// then; once the tick completes, it is.
///
/// Red with the pixel buffer's claim not held with the tick: the node hands
/// the slot out again, to be rewritten, before the GPU copied out of it. Red
/// with the copied pixel buffer's place looked for among the surfaces the
/// passes name alone: the tick is waited on instead of answered at its submit.
#[test]
fn a_pixel_buffer_an_import_samples_is_not_handed_out_again_before_the_gpu_copied_it() {
    let mut reader = AReaderBesideANodeHandingOnPixelBuffers::of_the_node("held_back_reader");
    let _seen = picture_whose_writes_signal(&reader.helper.sandbox, "held-back-seen");
    let program = reader.a_program_inverting_an_import_into("held-back-seen", &["texture_binding"]);
    let first = reader.a_pixel_buffer_of(GREEN_RGBA);
    let next = reader.a_pixel_buffer_of(BLUE_RGBA);
    let is_of_the_first_slot = |frame: &FrameProgramDeltaImportedSlot| {
        (frame.pool, frame.slot) == (first.pool, first.slot)
    };

    let held_back = GpuHeldBack::holding_the_next_list_of(&reader.helper);
    let gpu_held = held_back.guard();
    let reading_the_first = reader
        .helper
        .tick_ran(&a_delta_importing(&program, 1, first));
    assert_eq!(
        reading_the_first.outcome(),
        Some(FrameProgramTickOutcome::Submitted),
        "a tick sampling a pixel buffer is answered at its submit"
    );
    assert_eq!(
        reading_the_first
            .resources_of_the_pixel_buffers_read_after_the_answer()
            .collect::<Vec<_>>(),
        vec![0],
        "the import whose pixel buffer the GPU reads after the answer"
    );
    reader
        .helper
        .tick_ran(&a_delta_importing(&program, 2, next));
    let handed_out_while_held_back: Vec<_> = (0..HAND_OUTS_PAST_EVERY_SLOT)
        .map(|_| reader.a_pixel_buffer_of(BLUE_RGBA))
        .collect();
    assert!(
        !handed_out_while_held_back.iter().any(is_of_the_first_slot),
        "the first pixel buffer's slot was handed out again before the GPU copied out of it"
    );

    gpu_held.let_go();
    read_until_no_list_runs(&reader.helper);
    assert!(
        (0..HAND_OUTS_PAST_EVERY_SLOT)
            .map(|_| reader.a_pixel_buffer_of(BLUE_RGBA))
            .any(|frame| is_of_the_first_slot(&frame)),
        "the first pixel buffer's slot is handed out again once the tick reading it completed"
    );
}

/// A tick of a compile sampling a pixel buffer through its import is answered
/// once it is submitted: only then is the pixel buffer noted as read, for a CPU
/// write of it to wait for, and only an answer made then names it.
///
/// Red with the copy the engine records for the import not counted among those
/// out of a pixel buffer: the tick is answered while the rest of its compile
/// still prepares, naming no pixel buffer.
#[test]
fn a_tick_sampling_an_imported_pixel_buffer_is_answered_once_it_is_submitted() {
    let project = ProjectWithNodesOnTheBeat::stepping(&[("a_sampling", 0), ("b_held", 0)]);
    let held = MemberOnTheBeat::of("b_held", &project);
    let (helper, _worker) = a_helper_and_its_worker("a_sampling", &project, |tick| tick);
    let mut reader = AReaderBesideANodeHandingOnPixelBuffers::whose_reader_is(helper);
    let _seen = a_square_picture_whose_writes_signal(&reader.helper.sandbox, "sampled-seen", SIDE);
    let program = reader.a_program_inverting_an_import_into("sampled-seen", &["texture_binding"]);
    let channel = program
        .channel
        .clone()
        .expect("a retained program's reply names its channel");
    let green = reader.a_pixel_buffer_of(GREEN_RGBA);
    let sample = |tick| send_on_a_thread(channel.clone(), a_delta_importing(&program, tick, green));
    for tick in 1..=2 {
        let both = [sample(tick), held.tick_on_its_thread(tick, RED)];
        project.compile_until_each_is_answered(&both, true);
        for ticking in both {
            assert_it_ran(&ticking.join().expect("the tick is answered").1);
        }
    }

    let ticked = tick_with_the_rest_held(&held, 3, || sample(3), || ());

    assert!(
        !ticked.while_the_rest_was_held,
        "the tick is answered before anything notes the pixel buffer it reads"
    );
    assert_it_ran(&ticked.the_rest_answered);
    assert_eq!(
        ticked.answered.outcome(),
        Some(FrameProgramTickOutcome::Submitted)
    );
    assert_eq!(
        ticked
            .answered
            .resources_of_the_pixel_buffers_read_after_the_answer()
            .collect::<Vec<_>>(),
        vec![0]
    );
    reader.helper.assert_every_pixel_of_is(
        "sampled-seen",
        MAGENTA_RGBA,
        "the pixel buffer's green, inverted",
    );
}

/// A tick whose copy of an import's frame, ahead of its passes, is refused
/// names the import, and no pass.
///
/// Red with that refusal left unnamed: the answer names neither.
#[test]
fn a_tick_refused_for_the_copy_of_an_import_names_the_import() {
    let mut reader = AReaderBesideANodeHandingOnPixelBuffers::of_the_node("uncopied_reader");
    let _seen = a_registered_texture(&reader.helper.sandbox, "uncopied-seen", SIDE);
    let program = reader.a_program_inverting_an_import_into("uncopied-seen", &["texture_binding"]);
    let green = reader.a_pixel_buffer_of(GREEN_RGBA);
    let sandbox = reader.helper.sandbox.clone();
    tick_test_hooks::between_the_next_resolution_and_its_passes(move || {
        let copied_into = tick_test_hooks::the_handle_id_last_held_for_the_lists()
            .expect("the tick holds the texture its import is copied into");
        sandbox.unregister_texture(&copied_into);
    });
    let refused = reader.helper.tick(&a_delta_importing(&program, 1, green));
    assert_eq!(
        (
            refusal_of(&refused),
            refused.refused_pass,
            refused.refused_subject
        ),
        (
            Some(FrameProgramTickRefusal::RunRefused),
            FRAME_PROGRAM_ANSWER_NAMES_NONE,
            0
        )
    );
}
