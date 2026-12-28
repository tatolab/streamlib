// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a retained frame program holds from one frame to the next: a
//! temporal history whose previous view reads its fallback until a frame
//! writes it and again when a delta resets it, textures sized by the extent
//! a delta names, the textures a re-declaration no longer names let go of
//! as it is installed, and a program run no more once a registration it was
//! resolved against is released.

use super::retained_frame_program_under_test::{
    BLUE_RGBA, CYAN_RGBA, GREEN, GREEN_RGBA, HelperDeclaringPrograms, MAGENTA_RGBA, RED, RED_RGBA,
    a_compute_kernel, a_copy, a_delta_of, a_draw, a_draw_pass, a_drawn_sampled_and_copied_shape,
    a_fixed_square, a_program, a_registered_texture, a_surface, of_the_extent, refusal_of,
    taking_its_color_per_frame, with_the_color,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateComputeBindingKind, EscalateRequestAcquireTexture, EscalateRequestDeclareFrameProgram,
    EscalateRequestDispatchPass, EscalateRequestDispatchPassBinding, EscalateRequestExtent,
    EscalateRequestFrameProgramResource, EscalateRequestHistoryView,
    EscalateRequestHistoryWhenNeverWritten, EscalateRequestPass, EscalateRequestReleaseHandle,
    EscalateRequestTemporalHistoryView, EscalateRequestTextureHeldByTheEngine,
    EscalateRequestTextureShapeDeclared,
};
use crate::iceoryx2::{
    FrameProgramPassEnableBits, FrameProgramTickOutcome, FrameProgramTickRefusal,
};

const SIDE: u32 = 64;

/// A view of the `SIDE`² rgba8 temporal history `trail`.
fn the_trail(view: EscalateRequestHistoryView) -> EscalateRequestFrameProgramResource {
    EscalateRequestFrameProgramResource::History(EscalateRequestTemporalHistoryView {
        name: "trail".to_string(),
        shape: EscalateRequestTextureShapeDeclared {
            extent_rule: a_fixed_square(SIDE),
            format: "rgba8_unorm".to_string(),
            usage: vec![
                "render_attachment".to_string(),
                "texture_binding".to_string(),
            ],
        },
        view,
    })
}

/// The transient `name` held in `shape`.
fn a_transient(
    name: &str,
    shape: EscalateRequestTextureShapeDeclared,
) -> EscalateRequestFrameProgramResource {
    EscalateRequestFrameProgramResource::Transient(EscalateRequestTextureHeldByTheEngine {
        name: name.to_string(),
        shape,
    })
}

/// A retained program's never-written previous view reads its fallback,
/// cleared to red; once a tick wrote the current view, the next reads what
/// it wrote; a delta setting the history's reset bit has it read its
/// fallback again, and the tick after reads what the reset tick wrote.
///
/// Red with the reset bits unread: the reset tick reads the green the tick
/// before wrote, never its fallback.
#[test]
fn a_never_written_previous_view_reads_its_fallback_through_retention_and_a_history_reset() {
    let helper = HelperDeclaringPrograms::of_the_node("trail_node");
    let _seen = a_registered_texture(&helper.sandbox, "trail-seen", SIDE);
    let kept = helper.declare_ok(a_program(
        "trail",
        vec![
            the_trail(EscalateRequestHistoryView::Previous {
                when_never_written: Some(EscalateRequestHistoryWhenNeverWritten::Clear(
                    RED.to_vec(),
                )),
            }),
            the_trail(EscalateRequestHistoryView::Current),
            a_surface("trail-seen"),
        ],
        vec![
            a_draw_pass(a_draw(
                &helper.invert,
                2,
                Some(0),
                None,
                a_fixed_square(SIDE),
            )),
            a_draw_pass(a_draw(
                &helper.paint,
                1,
                None,
                Some(GREEN),
                a_fixed_square(SIDE),
            )),
        ],
        Vec::new(),
    ));
    assert_eq!(kept.histories, vec!["trail"]);

    for (tick, reset, expected, why) in [
        (
            1,
            false,
            CYAN_RGBA,
            "the never-written previous view reads its red fallback",
        ),
        (
            2,
            false,
            MAGENTA_RGBA,
            "the previous view reads the green tick 1 wrote",
        ),
        (3, true, CYAN_RGBA, "a reset history reads its fallback"),
        (
            4,
            false,
            MAGENTA_RGBA,
            "the tick after the reset reads what it wrote",
        ),
    ] {
        let mut delta = a_delta_of(&kept, tick);
        if reset {
            delta.history_reset = 1;
        }
        helper.tick_ran(&delta);
        helper.assert_every_pixel_of_is("trail-seen", expected, why);
    }
}

/// A program whose transient follows its extent reallocates the transient
/// at the extent a delta names, inside the tick and with no re-declaration:
/// a copy of it into a texture of the new extent runs, which a copy of one
/// extent into another is refused. A delta naming no extent is refused.
///
/// Red with the extent unread: the second tick's transient stays 64², and
/// its copy into the 32² texture is refused.
#[test]
fn an_extent_change_reallocates_extent_sized_transients_without_redeclaring() {
    let helper = HelperDeclaringPrograms::of_the_node("extent_node");
    let _wide = a_registered_texture(&helper.sandbox, "extent-wide", SIDE);
    let _narrow = a_registered_texture(&helper.sandbox, "extent-narrow", SIDE / 2);
    let mut request = a_program(
        "extent",
        vec![
            a_transient(
                "scratch",
                a_drawn_sampled_and_copied_shape(of_the_extent(0)),
            ),
            a_surface("extent-wide"),
            a_surface("extent-narrow"),
        ],
        vec![
            a_draw_pass(taking_its_color_per_frame(a_draw(
                &helper.paint,
                0,
                None,
                Some(RED),
                of_the_extent(0),
            ))),
            a_copy(0, 1, Some(0)),
            a_copy(0, 2, Some(1)),
        ],
        Vec::new(),
    );
    request.extent = Some(EscalateRequestExtent {
        width: SIDE,
        height: SIDE,
    });
    let kept = helper.declare_ok(request);

    for (tick, side, copy_bit, color, surface_id, expected) in [
        (1, SIDE, 0, RED, "extent-wide", RED_RGBA),
        (2, SIDE / 2, 1, GREEN, "extent-narrow", GREEN_RGBA),
    ] {
        let mut delta = a_delta_of(&kept, tick);
        delta.extent = [side, side];
        delta.pass_enabled = FrameProgramPassEnableBits::NONE;
        delta.pass_enabled.enable(copy_bit);
        with_the_color(&mut delta, &kept, 0, color);
        let answered = helper.tick_ran(&delta);
        assert_eq!(
            answered.epoch, kept.epoch,
            "the tick runs the declared epoch"
        );
        helper.assert_every_pixel_of_is(
            surface_id,
            expected,
            &format!("tick {tick} draws its transient at {side}² and copies it whole"),
        );
    }

    let mut no_extent = a_delta_of(&kept, 3);
    with_the_color(&mut no_extent, &kept, 0, RED);
    let refused = helper.tick(&no_extent);
    assert_eq!(refused.outcome(), Some(FrameProgramTickOutcome::Refused));
    assert_eq!(
        refusal_of(&refused),
        Some(FrameProgramTickRefusal::ExtentRefused)
    );
}

/// The program drawing `color` per frame into the transient `transient`
/// of `side`² and copying it into the registered texture `target`.
fn a_fixed_painting_copied_into(
    helper: &HelperDeclaringPrograms,
    transient: &str,
    side: u32,
    target: &str,
) -> EscalateRequestDeclareFrameProgram {
    a_program(
        "resized",
        vec![
            a_transient(
                transient,
                a_drawn_sampled_and_copied_shape(a_fixed_square(side)),
            ),
            a_surface(target),
        ],
        vec![
            a_draw_pass(taking_its_color_per_frame(a_draw(
                &helper.paint,
                0,
                None,
                Some(RED),
                a_fixed_square(side),
            ))),
            a_copy(0, 1, None),
        ],
        Vec::new(),
    )
}

/// A program re-declared after a resize, its shapes fixed at the new size,
/// draws correctly from the first delta naming its new epoch, and the
/// transient its earlier declaration held under a name the new one does not
/// name is let go of as it is installed.
///
/// Red with the let-go reverted: the earlier transient stays held for the
/// helper's lists, counted against its one-offs, after no program names it.
#[test]
fn a_redeclare_after_a_resize_draws_correctly() {
    let helper = HelperDeclaringPrograms::of_the_node("resize_node");
    let _wide = a_registered_texture(&helper.sandbox, "resize-wide", SIDE);
    let _narrow = a_registered_texture(&helper.sandbox, "resize-narrow", SIDE / 2);
    let before = helper.declare_ok(a_fixed_painting_copied_into(
        &helper,
        "scratch",
        SIDE,
        "resize-wide",
    ));
    let mut first = a_delta_of(&before, 1);
    with_the_color(&mut first, &before, 0, RED);
    helper.tick_ran(&first);
    helper.assert_every_pixel_of_is("resize-wide", RED_RGBA, "the program before the resize");
    let held_under = |name: &str| {
        helper
            .registry
            .locked_one_off_acquisitions_held_for_the_helper()
            .holds_textures_for_its_pass_lists_under(name)
    };
    assert!(
        held_under("scratch"),
        "the first declaration's transient is held"
    );

    let after = helper.declare_ok(a_fixed_painting_copied_into(
        &helper,
        "scratch at half",
        SIDE / 2,
        "resize-narrow",
    ));
    assert_eq!((after.program_id, after.epoch), (before.program_id, 2));
    assert!(
        held_under("scratch"),
        "the earlier declaration's transient is held until the new one is installed"
    );
    let mut resized = a_delta_of(&after, 2);
    with_the_color(&mut resized, &after, 0, GREEN);
    helper.tick_ran(&resized);
    helper.assert_every_pixel_of_is("resize-narrow", GREEN_RGBA, "the re-declared program");
    assert!(
        !held_under("scratch"),
        "the transient no program names is let go of as the new declaration is installed"
    );
    assert!(held_under("scratch at half"));
}

/// A texture the helper acquires, `side`² rgba8, drawn into and sampled;
/// answered with its handle id.
pub(super) fn a_texture_the_helper_acquires(helper: &HelperDeclaringPrograms, side: u32) -> String {
    let acquired = answered(
        &helper.sandbox,
        &helper.registry,
        EscalateRequest::AcquireTexture(EscalateRequestAcquireTexture {
            format: "rgba8_unorm".to_string(),
            height: side,
            mip_level_count: None,
            depth: None,
            node_output_pool: None,
            copied_into_by_a_frame_program: false,
            stays_in_the_node: false,
            request_id: "acquire-a-static-import".to_string(),
            texture_shape: None,
            usage: vec![
                "render_attachment".to_string(),
                "texture_binding".to_string(),
            ],
            width: side,
        }),
    );
    let EscalateResponse::Ok(ok) = acquired else {
        panic!("acquiring the texture failed: {acquired:?}");
    };
    ok.handle_id
}

/// Release `handle_id` as the helper does.
pub(super) fn release(helper: &HelperDeclaringPrograms, handle_id: &str) {
    let released = answered(
        &helper.sandbox,
        &helper.registry,
        EscalateRequest::ReleaseHandle(EscalateRequestReleaseHandle {
            handle_id: handle_id.to_string(),
            request_id: "release".to_string(),
        }),
    );
    assert!(
        matches!(released, EscalateResponse::Ok(_)),
        "releasing {handle_id} failed: {released:?}"
    );
}

/// A program sampling a texture the helper acquired runs until the helper
/// releases it; its next delta, and every one after, is answered
/// invalidated naming the texture's place in the program.
///
/// Red with the registrations unchecked: the tick after the release runs
/// the program over a texture the helper no longer holds.
#[test]
fn a_released_static_import_invalidates_the_program_naming_it() {
    let helper = HelperDeclaringPrograms::of_the_node("released_import_node");
    if crate::core::test_support::skipped_for_want_of_memory_export(helper.sandbox.host_inner()) {
        return;
    }
    let acquired = a_texture_the_helper_acquires(&helper, SIDE);
    let _seen = a_registered_texture(&helper.sandbox, "released-seen", SIDE);
    let mut painting = a_program(
        "paint the import",
        vec![a_surface(&acquired)],
        vec![a_draw_pass(a_draw(
            &helper.paint,
            0,
            None,
            Some(RED),
            a_fixed_square(SIDE),
        ))],
        Vec::new(),
    );
    painting.program = None;
    let painted = answered(
        &helper.sandbox,
        &helper.registry,
        EscalateRequest::DeclareFrameProgram(painting),
    );
    assert!(matches!(painted, EscalateResponse::Ok(_)), "{painted:?}");
    let kept = helper.declare_ok(a_program(
        "reader",
        vec![a_surface(&acquired), a_surface("released-seen")],
        vec![a_draw_pass(a_draw(
            &helper.invert,
            1,
            Some(0),
            None,
            a_fixed_square(SIDE),
        ))],
        Vec::new(),
    ));
    helper.tick_ran(&a_delta_of(&kept, 1));
    helper.assert_every_pixel_of_is("released-seen", CYAN_RGBA, "the acquired red, inverted");

    release(&helper, &acquired);
    for tick in [2, 3] {
        let invalidated = helper.tick(&a_delta_of(&kept, tick));
        assert_eq!(
            invalidated.outcome(),
            Some(FrameProgramTickOutcome::Invalidated)
        );
        assert_eq!(
            (refusal_of(&invalidated), invalidated.refused_subject),
            (Some(FrameProgramTickRefusal::ResourceReleased), 0),
            "tick {tick} names the released texture"
        );
    }
}

/// Paints every texel of its storage image blue.
const PAINT_THE_STORAGE_IMAGE_BLUE_SLANG: &str = "\
[[vk::binding(0, 0)]] [format(\"rgba8\")] RWTexture2D<float4> painted;
[numthreads(8, 8, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {
    painted[invocation.xy] = float4(0.0, 0.0, 1.0, 1.0);
}
";

/// Register the compute kernel painting its storage image blue, answered
/// with its id: the same id each time it is registered.
pub(super) fn register_the_blue_paint(helper: &HelperDeclaringPrograms) -> String {
    a_compute_kernel(helper, PAINT_THE_STORAGE_IMAGE_BLUE_SLANG)
}

/// The program `name` dispatching `kernel_id` over the storage image
/// `painted`, a `SIDE`² rgba8 texture registered for it, which is answered.
pub(super) fn a_blue_painting(
    helper: &HelperDeclaringPrograms,
    name: &str,
    kernel_id: &str,
    painted: &str,
) -> (
    EscalateRequestDeclareFrameProgram,
    crate::core::context::PooledTextureHandle,
) {
    let texture = helper
        .sandbox
        .escalate(|full| {
            let texture = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm)
                    .with_usage(TextureUsages::STORAGE_BINDING | TextureUsages::COPY_SRC),
            )?;
            full.register_texture(painted, texture.texture().clone());
            Ok(texture)
        })
        .expect("a storage image");
    let request = a_program(
        name,
        vec![a_surface(painted)],
        vec![EscalateRequestPass::Dispatch(EscalateRequestDispatchPass {
            name: None,
            kernel_id: kernel_id.to_string(),
            bindings: vec![EscalateRequestDispatchPassBinding {
                kind: EscalateComputeBindingKind::StorageImage,
                name: "painted".to_string(),
                resource: 0,
            }],
            group_count_x: SIDE / 8,
            group_count_y: SIDE / 8,
            group_count_z: 1,
            push_constants_hex: String::new(),
            enable_bit: None,
            slots: Default::default(),
        })],
        Vec::new(),
    );
    (request, texture)
}

/// A program dispatching a compute kernel the helper registered runs until
/// the helper releases the kernel's last registration; its next delta is
/// answered invalidated naming the pass that ran the kernel.
///
/// Red with the kernel's hold unchecked: the tick after the release runs a
/// kernel the helper no longer holds, through the program's own reference.
#[test]
fn a_released_kernel_invalidates_the_program_naming_its_pass() {
    let helper = HelperDeclaringPrograms::of_the_node("released_kernel_node");
    let kernel_id = register_the_blue_paint(&helper);
    let (request, _painted) = a_blue_painting(&helper, "dispatching", &kernel_id, "kernel-painted");
    let kept = helper.declare_ok(request);
    helper.tick_ran(&a_delta_of(&kept, 1));
    helper.assert_every_pixel_of_is("kernel-painted", BLUE_RGBA, "the kernel paints blue");

    release(&helper, &kernel_id);
    let invalidated = helper.tick(&a_delta_of(&kept, 2));
    assert_eq!(
        invalidated.outcome(),
        Some(FrameProgramTickOutcome::Invalidated)
    );
    assert_eq!(
        (refusal_of(&invalidated), invalidated.refused_pass),
        (Some(FrameProgramTickRefusal::KernelReleased), 0)
    );
}

/// A program re-declared after a kernel release, and declared the same once more
/// before any tick installs the new declaration, keeps the epoch the first
/// re-declaration was numbered, and its tick runs.
///
/// Red with the pending declaration judged by the release that ended the
/// current one: each same declaration is numbered an epoch of its own until a
/// tick installs one.
#[test]
fn the_same_declaration_twice_after_a_release_is_one_epoch() {
    let helper = HelperDeclaringPrograms::of_the_node("redeclared_twice_after_a_release_node");
    let kernel_id = register_the_blue_paint(&helper);
    let (request, _painted) =
        a_blue_painting(&helper, "repainting twice", &kernel_id, "repainted twice");
    let first = helper.declare_ok(request.clone());
    helper.tick_ran(&a_delta_of(&first, 1));

    release(&helper, &kernel_id);
    assert_eq!(register_the_blue_paint(&helper), kernel_id);
    let again = helper.declare_ok(request.clone());
    let once_more = helper.declare_ok(request);
    assert_eq!(
        (again.epoch, once_more.epoch),
        (first.epoch + 1, first.epoch + 1),
        "the same declaration, still to be installed, is one epoch"
    );
    helper.tick_ran(&a_delta_of(&once_more, 2));
    helper.assert_every_pixel_of_is(
        "repainted twice",
        BLUE_RGBA,
        "the declaration once installed runs",
    );
}

/// A program re-declared, the same as its latest, after a kernel it was
/// resolved against was released and registered again, before any tick saw
/// the release, is numbered its next epoch, resolved against the kernel as
/// held now, and its tick runs.
///
/// Red with the same declaration keeping its epoch whatever was released
/// since: the re-declaration is answered with the dead epoch, and its tick
/// is answered invalidated.
#[test]
fn a_program_re_declared_after_a_release_is_numbered_a_new_epoch_and_runs() {
    let helper = HelperDeclaringPrograms::of_the_node("redeclared_after_a_release_node");
    let kernel_id = register_the_blue_paint(&helper);
    let (request, _painted) = a_blue_painting(&helper, "repainting", &kernel_id, "repainted");
    let first = helper.declare_ok(request.clone());
    helper.tick_ran(&a_delta_of(&first, 1));

    release(&helper, &kernel_id);
    assert_eq!(
        register_the_blue_paint(&helper),
        kernel_id,
        "the kernel registered again is named by the same id"
    );
    let again = helper.declare_ok(request);
    assert_eq!(
        (again.program_id, again.epoch),
        (first.program_id, first.epoch + 1),
        "a declaration resolved against a released registration is not the latest's epoch"
    );
    helper.tick_ran(&a_delta_of(&again, 2));
    helper.assert_every_pixel_of_is(
        "repainted",
        BLUE_RGBA,
        "the new epoch runs the kernel as held now",
    );
}
