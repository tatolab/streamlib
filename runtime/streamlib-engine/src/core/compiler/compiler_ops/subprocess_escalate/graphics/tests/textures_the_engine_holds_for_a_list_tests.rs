// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The textures a list names that the engine holds for it: the frame of a
//! node output pool it picks for an export, a transient, and the two textures
//! of a temporal history; and one texture a list names under two surface ids.

use super::super::super::pass_lists::tick_test_hooks;
use super::graphics_draw_batch_tests::seed;
use super::graphics_draw_rendering_and_synchronization_tests::{
    registered_draw_source_and_target, sampled_pass_draw_req,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::acquisition::{
    PublishedThroughAPool, allocate_a_texture_the_engine_holds_for_the_helper,
    texture_format_and_usage_of_the_wire,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestAcquireTexture, EscalateRequestExportedTexture, EscalateRequestExtent,
    EscalateRequestExtentRule, EscalateRequestFrameProgramResource, EscalateRequestHistoryView,
    EscalateRequestTemporalHistoryView, EscalateRequestTextureHeldByTheEngine,
    EscalateRequestTextureShapeDeclared,
};

/// `request` with each resource named by a stand-in of `held` named instead as
/// the resource the stand-in stands for.
fn with_the_engine_holding(
    request: EscalateRequest,
    held: &[(&str, EscalateRequestFrameProgramResource)],
) -> EscalateRequest {
    let EscalateRequest::DeclareFrameProgram(mut list) = request else {
        unreachable!("a list under test is a declare_frame_program op")
    };
    for resource in &mut list.resources {
        if let EscalateRequestFrameProgramResource::SurfaceId(surface_id) = resource
            && let Some((_, stands_for)) = held.iter().find(|(stand_in, _)| stand_in == surface_id)
        {
            *resource = stands_for.clone();
        }
    }
    EscalateRequest::DeclareFrameProgram(list)
}

/// The side of the square texture [`a_drawn_and_sampled_texture`] names.
const SIDE_OF_A_DRAWN_AND_SAMPLED_TEXTURE: u32 = 64;

/// The extent rule of a fixed square texture of `side`.
fn a_fixed_square_of(side: u32) -> EscalateRequestExtentRule {
    EscalateRequestExtentRule::Fixed(EscalateRequestExtent {
        width: side,
        height: side,
    })
}

/// A `side`² rgba8 shape a draw renders into and a later draw samples.
fn a_drawn_and_sampled_square_of(side: u32) -> EscalateRequestTextureShapeDeclared {
    EscalateRequestTextureShapeDeclared {
        extent_rule: a_fixed_square_of(side),
        format: "rgba8_unorm".to_string(),
        usage: vec![
            "render_attachment".to_string(),
            "texture_binding".to_string(),
        ],
    }
}

/// A 64² texture a draw renders into and a later draw samples, as the wire
/// names one.
fn a_drawn_and_sampled_texture(name: &str) -> EscalateRequestTextureHeldByTheEngine {
    EscalateRequestTextureHeldByTheEngine {
        name: name.to_string(),
        shape: a_drawn_and_sampled_square_of(SIDE_OF_A_DRAWN_AND_SAMPLED_TEXTURE),
    }
}

fn an_export_through(output_pool_key: &str) -> EscalateRequestFrameProgramResource {
    EscalateRequestFrameProgramResource::Export(EscalateRequestExportedTexture {
        output_pool_key: output_pool_key.to_string(),
        rotation_depth: 2,
        shape: a_drawn_and_sampled_square_of(SIDE_OF_A_DRAWN_AND_SAMPLED_TEXTURE),
    })
}

fn the_history_view(
    name: &str,
    view: EscalateRequestHistoryView,
) -> EscalateRequestFrameProgramResource {
    let texture = a_drawn_and_sampled_texture(name);
    EscalateRequestFrameProgramResource::History(EscalateRequestTemporalHistoryView {
        name: texture.name,
        shape: texture.shape,
        view,
    })
}

/// Run `request`, answered Ok.
fn run_ok(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    request: EscalateRequest,
) -> EscalateResponseOk {
    match answered(sandbox, registry, request) {
        EscalateResponse::Ok(ok) => ok,
        other => panic!("the list was refused: {other:?}"),
    }
}

/// An inverting kernel, a seeded source and a target the tests read back.
struct InvertingSetUp {
    sandbox: GpuContextLimitedAccess,
    registry: std::sync::Arc<EscalateHandleRegistry>,
    inverting: String,
    source_id: String,
    target_id: String,
    held: (
        crate::core::context::PooledTextureHandle,
        crate::core::context::PooledTextureHandle,
    ),
}

fn inverting_set_up(prefix: &str) -> Option<InvertingSetUp> {
    let sandbox = make_gpu_sandbox_if_available()?;
    let registry = EscalateHandleRegistry::new();
    let inverting = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang(
            &format!("{prefix}-invert"),
            INVERT_SAMPLED_INPUT_FRAGMENT_SLANG,
        ),
    )
    .handle_id;
    let source_id = format!("{prefix}-source");
    let target_id = format!("{prefix}-target");
    let held = registered_draw_source_and_target(&sandbox, &source_id, &target_id);
    seed(&sandbox, held.0.texture(), &source_id);
    Some(InvertingSetUp {
        sandbox,
        registry,
        inverting,
        source_id,
        target_id,
        held,
    })
}

impl InvertingSetUp {
    /// The target's pixels, each asserted to be the seed inverted twice.
    fn assert_the_target_holds_the_seed(&self, why: &str) {
        let pixels = every_pixel_of(&self.sandbox, self.held.1.texture(), 64);
        for (pixel_index, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
            for (channel, (got, want)) in pixel.iter().zip(SEED_RGBA).enumerate() {
                assert!(
                    got.abs_diff(want) <= 1,
                    "pixel {pixel_index} channel {channel} is {got}, want {want}: {why}"
                );
            }
        }
    }

    /// A list drawing the source inverted into `first`, then `first`
    /// inverted into the target.
    fn the_seed_inverted_twice_through(&self, first: &str) -> EscalateRequest {
        batch_of(
            "",
            vec![
                sampled_pass_draw_req("", &self.inverting, &self.source_id, first),
                sampled_pass_draw_req("", &self.inverting, first, &self.target_id),
            ],
        )
    }
}

/// An export is drawn into the frame the engine picks from its node output
/// pool as it runs the list, and the reply names that frame, which another
/// list then reads by its id; the next list exporting through the pool is
/// handed another frame.
///
/// Mental-revert: picking no frame leaves the export's stand-in unresolved,
/// and the list is refused naming a surface it cannot resolve.
#[test]
fn a_list_draws_into_the_frame_the_engine_picks_for_its_export_and_names_it() {
    let Some(set_up) = inverting_set_up("export") else {
        println!("a_list_draws_into_the_frame_the_engine_picks_for_its_export: no GPU — skipping");
        return;
    };
    let export = |request| {
        with_the_engine_holding(request, &[("exported", an_export_through("export-pool"))])
    };
    let exported = run_ok(
        &set_up.sandbox,
        &set_up.registry,
        export(batch_of_one(sampled_pass_draw_req(
            "",
            &set_up.inverting,
            &set_up.source_id,
            "exported",
        ))),
    );
    let frames = exported
        .exported_frames
        .expect("the reply names the exported frame");
    assert_eq!(frames.len(), 1);
    let frame = &frames[0];
    assert!(
        frame.handle_id.contains('#'),
        "a node output pool's frame is named `<slot>#<generation>`: {}",
        frame.handle_id
    );
    assert_eq!(
        frame.gpu_pool_slot_frame.is_some(),
        set_up.sandbox.host_inner().surface_store().is_some(),
        "the frame's descriptor rides the reply wherever a claim table covers its pool, as an \
         acquire's does"
    );

    run_ok(
        &set_up.sandbox,
        &set_up.registry,
        batch_of_one(sampled_pass_draw_req(
            "",
            &set_up.inverting,
            &frame.handle_id,
            &set_up.target_id,
        )),
    );
    set_up.assert_the_target_holds_the_seed("the exported frame read back by its id");

    let next = run_ok(
        &set_up.sandbox,
        &set_up.registry,
        export(batch_of_one(sampled_pass_draw_req(
            "",
            &set_up.inverting,
            &set_up.source_id,
            "exported",
        ))),
    );
    let next_frame = &next.exported_frames.expect("the next frame")[0];
    assert_ne!(
        next_frame.handle_id, frame.handle_id,
        "each list's export is a frame of its own"
    );
}

/// A transient is drawn into and read within one list, and every list naming
/// it is handed the one texture the engine holds under its name.
///
/// Mental-revert: allocating a transient each list holds one more texture
/// each frame.
#[test]
fn a_transient_is_written_and_read_within_a_list_and_held_across_lists() {
    let Some(set_up) = inverting_set_up("transient") else {
        println!("a_transient_is_written_and_read_within_a_list: no GPU — skipping");
        return;
    };
    for frame in 0..3 {
        run_ok(
            &set_up.sandbox,
            &set_up.registry,
            with_the_engine_holding(
                set_up.the_seed_inverted_twice_through("between"),
                &[(
                    "between",
                    EscalateRequestFrameProgramResource::Transient(a_drawn_and_sampled_texture(
                        "between",
                    )),
                )],
            ),
        );
        set_up.assert_the_target_holds_the_seed(&format!("frame {frame}"));
    }
    assert_eq!(
        set_up
            .registry
            .locked_one_off_acquisitions_held_for_the_helper()
            .held_count(),
        1,
        "one texture for every list naming the transient"
    );
}

/// A frame reads, as its history's previous texture, what the frame before
/// wrote as its current one.
///
/// Mental-revert: never flipping the history has the second frame read a
/// texture nothing wrote.
#[test]
fn a_frame_reads_the_history_the_frame_before_wrote() {
    let Some(set_up) = inverting_set_up("history") else {
        println!("a_frame_reads_the_history_the_frame_before_wrote: no GPU — skipping");
        return;
    };
    run_ok(
        &set_up.sandbox,
        &set_up.registry,
        with_the_engine_holding(
            batch_of_one(sampled_pass_draw_req(
                "",
                &set_up.inverting,
                &set_up.source_id,
                "written",
            )),
            &[(
                "written",
                the_history_view("trail", EscalateRequestHistoryView::Current),
            )],
        ),
    );
    run_ok(
        &set_up.sandbox,
        &set_up.registry,
        with_the_engine_holding(
            batch_of_one(sampled_pass_draw_req(
                "",
                &set_up.inverting,
                "read",
                &set_up.target_id,
            )),
            &[(
                "read",
                the_history_view(
                    "trail",
                    EscalateRequestHistoryView::Previous {
                        when_never_written: None,
                    },
                ),
            )],
        ),
    );
    set_up.assert_the_target_holds_the_seed("the second frame read the first frame's history");
    assert_eq!(
        set_up
            .registry
            .locked_one_off_acquisitions_held_for_the_helper()
            .held_count(),
        2,
        "a history is two textures"
    );
}

/// What the engine holds for the node's lists under `name`, as `held_as`, in
/// the shape [`a_drawn_and_sampled_texture`] names; `None` where it holds
/// nothing so.
fn held_in_the_drawn_and_sampled_shape(
    registry: &EscalateHandleRegistry,
    name: &str,
    held_as: crate::core::context::HeldForThePassListsAs,
) -> Option<crate::core::context::HeldForAPassList> {
    registry
        .locked_one_off_acquisitions_held_for_the_helper()
        .already_held_for_its_pass_lists(
            name,
            held_as,
            &the_shape_of_a_drawn_and_sampled_texture(SIDE_OF_A_DRAWN_AND_SAMPLED_TEXTURE),
        )
}

/// Whether the previous texture of the history `name`, held in the shape
/// [`a_drawn_and_sampled_texture`] names, was written by a list.
fn the_previous_view_is_written(registry: &EscalateHandleRegistry, name: &str) -> bool {
    held_in_the_drawn_and_sampled_shape(
        registry,
        name,
        crate::core::context::HeldForThePassListsAs::TemporalHistory,
    )
    .expect("the engine holds the history")
    .previous_view_written
}

/// A history's previous texture reads as never written after a list that
/// only reads it, and as written once a list drawing into its current
/// texture is submitted and the history flips.
///
/// Mental-revert: noting the current texture written for every history a
/// list names reads the history as written after the list that only read
/// it.
#[test]
fn a_history_s_previous_view_is_written_once_a_list_drawing_its_current_view_is_submitted() {
    let set_up = inverting_set_up("history-written").expect("the rig must produce a GPU context");
    run_ok(
        &set_up.sandbox,
        &set_up.registry,
        with_the_engine_holding(
            batch_of_one(sampled_pass_draw_req(
                "",
                &set_up.inverting,
                "read",
                &set_up.target_id,
            )),
            &[(
                "read",
                the_history_view(
                    "echo",
                    EscalateRequestHistoryView::Previous {
                        when_never_written: None,
                    },
                ),
            )],
        ),
    );
    assert!(
        !the_previous_view_is_written(&set_up.registry, "echo"),
        "a list only reading the previous texture writes neither"
    );
    run_ok(
        &set_up.sandbox,
        &set_up.registry,
        with_the_engine_holding(
            batch_of_one(sampled_pass_draw_req(
                "",
                &set_up.inverting,
                &set_up.source_id,
                "written",
            )),
            &[(
                "written",
                the_history_view("echo", EscalateRequestHistoryView::Current),
            )],
        ),
    );
    assert!(
        the_previous_view_is_written(&set_up.registry, "echo"),
        "the texture the list drew into is the previous one, written, once the history flips"
    );
}

/// A list naming one texture under two surface ids, two resources of the
/// list: a later pass reads, through one id, what an earlier pass drew
/// through the other.
///
/// Mental-revert: barriering each resource from the layout its own last
/// access left, rather than from the layout the recording last left its
/// image in, has the later pass sample the texture in the layout it was drawn
/// in.
#[test]
fn one_texture_named_under_two_surface_ids_is_read_after_it_is_drawn() {
    let Some(set_up) = inverting_set_up("aliased") else {
        println!("one_texture_named_under_two_surface_ids: no GPU — skipping");
        return;
    };
    let aliased = set_up
        .sandbox
        .escalate(|full| {
            let texture = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(64, 64, TextureFormat::Rgba8Unorm)
                    .with_usage(TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING),
            )?;
            full.register_texture("aliased-drawn", texture.texture().clone());
            full.register_texture("aliased-read", texture.texture().clone());
            Ok(texture)
        })
        .expect("one texture under two ids");

    run_ok(
        &set_up.sandbox,
        &set_up.registry,
        batch_of(
            "",
            vec![
                sampled_pass_draw_req("", &set_up.inverting, &set_up.source_id, "aliased-drawn"),
                sampled_pass_draw_req("", &set_up.inverting, "aliased-read", &set_up.target_id),
            ],
        ),
    );
    set_up.assert_the_target_holds_the_seed("read through the other id");
    drop(aliased);
}

/// The shape the engine holds a transient of `width`² of
/// [`a_drawn_and_sampled_texture`] under, its usage parsed as the wire's is.
fn the_shape_of_a_drawn_and_sampled_texture(
    width: u32,
) -> crate::core::context::OneOffAcquisitionShape {
    let texture = a_drawn_and_sampled_texture("");
    let (format, usage) = texture_format_and_usage_of_the_wire(
        &texture.shape.format,
        &texture.shape.usage,
        PublishedThroughAPool::NeverPublished,
    )
    .expect("a format and usage the wire names");
    crate::core::context::OneOffAcquisitionShape::Texture {
        width,
        height: width,
        format,
        usage,
    }
}

/// A transient declared in a new shape by a list whose escalate holding its
/// replacement then fails, as one whose device wait fails does, is put back
/// as the last accepted list left it, still registered and held under its
/// name, and its replacement is let go of, its registration given up.
///
/// Red with the replacement kept: the refused list leaves the name holding a
/// texture of the shape no accepted list declared, and the original is let
/// go of. Red with what the holder lets go of left registered: the
/// replacement is still registered in the parent's texture cache.
#[test]
fn a_transient_replaced_by_a_failed_escalate_is_put_back() {
    let set_up = inverting_set_up("let-go")
        .expect("a GPU for a_transient_replaced_by_a_failed_escalate_is_put_back");
    let the_transient_of_width = |width| {
        EscalateRequestFrameProgramResource::Transient(EscalateRequestTextureHeldByTheEngine {
            shape: a_drawn_and_sampled_square_of(width),
            ..a_drawn_and_sampled_texture("between")
        })
    };
    run_ok(
        &set_up.sandbox,
        &set_up.registry,
        with_the_engine_holding(
            set_up.the_seed_inverted_twice_through("between"),
            &[("between", the_transient_of_width(64))],
        ),
    );
    let held_before = set_up
        .registry
        .locked_one_off_acquisitions_held_for_the_helper()
        .already_held_for_its_pass_lists(
            "between",
            crate::core::context::HeldForThePassListsAs::Transient,
            &the_shape_of_a_drawn_and_sampled_texture(64),
        )
        .expect("the transient is held")
        .current_handle_id;
    assert!(
        set_up
            .sandbox
            .host_inner()
            .producer_registered_texture_for_surface_id(&held_before)
            .is_some(),
        "a held transient is registered in the parent's texture cache"
    );

    set_up
        .registry
        .fail_the_next_escalate_holding_textures_for_the_pass_lists_once_they_are_held();
    let refused = refusal_message(answered(
        &set_up.sandbox,
        &set_up.registry,
        with_the_engine_holding(
            set_up.the_seed_inverted_twice_through("between"),
            &[("between", the_transient_of_width(32))],
        ),
    ));
    assert!(
        refused.contains("failed once it held them"),
        "the list is refused with the escalate's failure: {refused}"
    );
    assert!(
        set_up
            .sandbox
            .host_inner()
            .producer_registered_texture_for_surface_id(&held_before)
            .is_some(),
        "the transient put back is still registered in the parent's texture cache"
    );
    let replacement = tick_test_hooks::the_handle_id_last_held_for_the_lists()
        .expect("the failed escalate held a replacement");
    assert_ne!(replacement, held_before);
    assert!(
        set_up
            .sandbox
            .host_inner()
            .producer_registered_texture_for_surface_id(&replacement)
            .is_none(),
        "the replacement let go of is no longer registered in the parent's texture cache"
    );
    let held_for_the_helper = set_up
        .registry
        .locked_one_off_acquisitions_held_for_the_helper();
    assert_eq!(
        held_for_the_helper
            .already_held_for_its_pass_lists(
                "between",
                crate::core::context::HeldForThePassListsAs::Transient,
                &the_shape_of_a_drawn_and_sampled_texture(64),
            )
            .map(|held| held.current_handle_id),
        Some(held_before),
        "the name holds the transient the last accepted list left it"
    );
    assert_eq!(
        held_for_the_helper
            .held_or_reserved_count_of_shape(&the_shape_of_a_drawn_and_sampled_texture(32)),
        0,
        "the replacement is let go of"
    );
    assert_eq!(held_for_the_helper.held_count(), 1);
}

/// A texture the engine holds for a node's lists never leaves the parent: it
/// takes no cross-process flavor and no timeline pair, the parent's texture
/// cache resolves it by its id as a texture no other process imports, and
/// letting go of it sends the surface-share service no release, while a
/// texture a helper acquired is registered as one another process may import
/// and letting go of it sends a release.
///
/// Mental-revert: allocating it as a texture a helper receives takes an
/// exportable flavor and a timeline pair where the device has them, and
/// refuses it outright where the device exports no DMA-BUF and the format
/// cannot cross as OPAQUE_FD; holding it as a texture a helper acquired sends
/// the surface-share service a release of an id it never checked in;
/// registering it as any flat color texture is registered has a list writing
/// it wait for the GPU as for a texture another process reads.
#[test]
fn a_texture_the_engine_holds_for_a_list_takes_no_export() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_texture_the_engine_holds_for_a_list_takes_no_export: no GPU — skipping");
        return;
    };
    let (handle_id, held) = sandbox
        .escalate(|full| {
            allocate_a_texture_the_engine_holds_for_the_helper(
                full,
                64,
                64,
                TextureFormat::Rgba8Unorm,
                TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
            )
        })
        .expect("a texture the engine holds allocates");
    assert_it_takes_no_cross_process_flavor_and_no_timeline_pair(&held);
    let registered = sandbox
        .host_inner()
        .producer_registered_texture_for_surface_id(&handle_id)
        .expect("the parent's texture cache resolves it by its id");
    assert!(
        !registered.may_cross_a_process(),
        "a texture no other process reads is registered as one no other process imports"
    );
    assert!(
        !held.owes_a_surface_share_release(),
        "a texture no other process reads was never checked in with the surface-share service"
    );

    let registry = EscalateHandleRegistry::new();
    let acquired_by_a_helper = handle_escalate_op(
        &sandbox,
        &registry,
        &WhatAHelperPlacedNodeReaches::default(),
        EscalateRequest::AcquireTexture(EscalateRequestAcquireTexture {
            depth: None,
            mip_level_count: None,
            texture_shape: None,
            request_id: "acquired-by-a-helper".to_string(),
            width: 64,
            height: 64,
            format: "rgba8_unorm".to_string(),
            node_output_pool: None,
            copied_into_by_a_frame_program: false,
            usage: vec![
                "render_attachment".to_string(),
                "texture_binding".to_string(),
            ],
        }),
    );
    let acquired_handle_id = match acquired_by_a_helper {
        Some(EscalateResponse::Ok(acquired)) => acquired.handle_id,
        other => panic!("a helper acquires a texture: {other:?}"),
    };
    assert!(
        registry.read_the_one_off_held_under(&acquired_handle_id, |acquired| {
            acquired.is_some_and(RegisteredHandle::owes_a_surface_share_release)
        }),
        "a texture a helper acquired owes the surface-share service its release"
    );
    assert!(
        sandbox
            .host_inner()
            .producer_registered_texture_for_surface_id(&acquired_handle_id)
            .expect("the parent's texture cache resolves a texture a helper acquired")
            .may_cross_a_process(),
        "a texture a helper acquired is registered as one another process may import"
    );
}

/// `held` is a pooled texture with no timeline pair, in memory exported
/// neither as OPAQUE_FD nor as a DMA-BUF render target.
#[cfg(target_os = "linux")]
fn assert_it_takes_no_cross_process_flavor_and_no_timeline_pair(held: &RegisteredHandle) {
    let RegisteredHandle::Texture {
        texture,
        produce_done,
        consume_done,
        ..
    } = held
    else {
        panic!("a texture the engine holds is held as a pooled texture");
    };
    assert!(
        produce_done.is_none() && consume_done.is_none(),
        "a texture no other process reads has no timeline pair"
    );
    let vulkan_texture = crate::host_rhi::HostTextureExt::vulkan_inner(texture.texture());
    assert!(
        !vulkan_texture.is_opaque_fd_export(),
        "a texture no other process reads is no OPAQUE_FD export"
    );
    assert!(
        !vulkan_texture.is_a_dma_buf_image_with_a_tiled_drm_format_modifier(),
        "a texture no other process reads is no DMA-BUF render target"
    );
}

/// `held` is a pooled texture with no timeline pair, over no IOSurface.
#[cfg(target_os = "macos")]
fn assert_it_takes_no_cross_process_flavor_and_no_timeline_pair(held: &RegisteredHandle) {
    let RegisteredHandle::Texture {
        texture,
        timeline_pair,
        ..
    } = held
    else {
        panic!("a texture the engine holds is held as a pooled texture");
    };
    assert!(
        timeline_pair.is_none(),
        "a texture no other process reads has no timeline pair"
    );
    assert!(
        crate::host_rhi::HostTextureExt::vulkan_inner(texture.texture())
            .backing_iosurface()
            .is_none(),
        "a texture no other process reads is over no IOSurface"
    );
}

/// On a device that exports no DMA-BUF and cannot export the texture as
/// OPAQUE_FD, a texture the engine holds for a list still allocates, while a
/// helper acquiring one of the same format and usage is refused.
///
/// Mental-revert: allocating the engine's texture as one a helper receives
/// refuses it too, and the list naming it cannot run.
#[cfg(target_os = "linux")]
#[test]
fn where_no_texture_can_cross_the_engine_still_holds_one_and_a_helper_is_refused_it() {
    use crate::core::compiler::compiler_ops::subprocess_escalate::acquisition::with_the_device_exporting_nothing;

    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("where_no_texture_can_cross: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let acquired_by_a_helper = with_the_device_exporting_nothing(|| {
        handle_escalate_op(
            &sandbox,
            &registry,
            &WhatAHelperPlacedNodeReaches::default(),
            EscalateRequest::AcquireTexture(EscalateRequestAcquireTexture {
                depth: None,
                mip_level_count: None,
                texture_shape: None,
                request_id: "acquired-by-a-helper".to_string(),
                width: 64,
                height: 64,
                format: "rgba16_float".to_string(),
                node_output_pool: None,
                copied_into_by_a_frame_program: false,
                usage: vec![
                    "render_attachment".to_string(),
                    "texture_binding".to_string(),
                ],
            }),
        )
    });
    match acquired_by_a_helper {
        Some(EscalateResponse::Err(refused)) => assert!(
            refused
                .message
                .contains("cannot cross to a node interpreter"),
            "a helper is refused a texture that cannot cross: {}",
            refused.message
        ),
        other => panic!("a helper was handed a texture that cannot cross: {other:?}"),
    }

    let held_by_the_engine = with_the_device_exporting_nothing(|| {
        sandbox.escalate(|full| {
            allocate_a_texture_the_engine_holds_for_the_helper(
                full,
                64,
                64,
                TextureFormat::Rgba16Float,
                TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
            )
        })
    });
    if let Err(refused) = held_by_the_engine {
        panic!("the engine holds a texture no helper can receive: {refused}");
    }
}

/// A list counted in a frame, naming a transient and a kernel no one
/// registered, is answered with a refusal naming the kernel rather than
/// dropped, holds no texture for the transient, and is numbered no batch:
/// the next list is numbered the next batch after the list before.
///
/// Mental-revert: admitting the list and resolving its resources before its
/// passes are resolved holds the transient's texture and numbers the refused
/// list, so the next list skips a batch.
#[test]
fn a_list_naming_an_unknown_kernel_is_refused_before_it_is_numbered_or_holds_anything() {
    let set_up = inverting_set_up("refusal-order").expect("the rig must produce a GPU context");
    let in_frame = |request: EscalateRequest, frame_number: u64| {
        let EscalateRequest::DeclareFrameProgram(mut list) = request else {
            unreachable!("a list under test is a declare_frame_program op")
        };
        list.frame_number = Some(frame_number);
        EscalateRequest::DeclareFrameProgram(list)
    };
    let a_valid_list = || {
        batch_of_one(sampled_pass_draw_req(
            "",
            &set_up.inverting,
            &set_up.source_id,
            &set_up.target_id,
        ))
    };
    let before = run_ok(
        &set_up.sandbox,
        &set_up.registry,
        in_frame(a_valid_list(), 1),
    )
    .batch_number
    .expect("a list's reply carries its number");
    let held_before = set_up
        .registry
        .locked_one_off_acquisitions_held_for_the_helper()
        .held_count();

    let refused = answered(
        &set_up.sandbox,
        &set_up.registry,
        in_frame(
            with_the_engine_holding(
                batch_of_one(sampled_pass_draw_req(
                    "",
                    "no-kernel-under-this-id",
                    &set_up.source_id,
                    "scratch",
                )),
                &[(
                    "scratch",
                    EscalateRequestFrameProgramResource::Transient(a_drawn_and_sampled_texture(
                        "scratch",
                    )),
                )],
            ),
            2,
        ),
    );
    let refusal = refusal_message(refused);
    assert!(
        refusal.contains("no kernel registered under id \"no-kernel-under-this-id\""),
        "the list is refused naming the unknown kernel: {refusal}"
    );
    assert!(
        held_in_the_drawn_and_sampled_shape(
            &set_up.registry,
            "scratch",
            crate::core::context::HeldForThePassListsAs::Transient,
        )
        .is_none(),
        "a refused list holds no texture for the transient it names"
    );
    assert_eq!(
        set_up
            .registry
            .locked_one_off_acquisitions_held_for_the_helper()
            .held_count(),
        held_before,
        "a refused list holds nothing new"
    );

    let after = run_ok(
        &set_up.sandbox,
        &set_up.registry,
        in_frame(a_valid_list(), 2),
    )
    .batch_number
    .expect("a list's reply carries its number");
    assert_eq!(after, before + 1, "the refused list was numbered no batch");
}

/// A list drawing through a transient into a picture whose writes signal a
/// completion timeline is answered at its submit while the GPU is held back
/// from drawing it, and its picture holds the seed once let go; the same list
/// drawing through a flat color texture registered as one another process may
/// import, which carries no completion timeline, waits for the GPU instead.
///
/// Mental-revert: registering a transient as any flat color texture is
/// registered has the list drawing it wait for the GPU, refused once the wait
/// runs out while the GPU is held back.
#[cfg(target_os = "linux")]
#[test]
fn a_list_drawing_through_a_transient_is_answered_at_its_submit() {
    use super::a_picture_handed_off_at_its_submit_tests::{
        A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER, assert_the_batch_waited_on_the_gpu_while_held_back,
        picture_whose_writes_signal,
    };
    use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_held_back_by_a_test_fixture::GpuLetGoOnDrop;
    use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

    let set_up = inverting_set_up("at-its-submit").expect("the rig must produce a GPU context");
    let sandbox = &set_up.sandbox;
    let host_device = std::sync::Arc::clone(&sandbox.host_inner().device().inner);
    let (picture, _) = picture_whose_writes_signal(sandbox, "at-its-submit-picture");
    let _crossing = sandbox
        .escalate(|full| {
            let crossing = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(64, 64, TextureFormat::Rgba8Unorm)
                    .with_usage(TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING),
            )?;
            full.register_texture("at-its-submit-crossing", crossing.texture().clone());
            Ok(crossing)
        })
        .expect("a flat color texture another process may import");
    let drawing_through = |between: &str| {
        let list = batch_of(
            "",
            vec![
                sampled_pass_draw_req("", &set_up.inverting, &set_up.source_id, between),
                sampled_pass_draw_req("", &set_up.inverting, between, "at-its-submit-picture"),
            ],
        );
        with_the_engine_holding(
            list,
            &[(
                "between",
                EscalateRequestFrameProgramResource::Transient(a_drawn_and_sampled_texture(
                    "between",
                )),
            )],
        )
    };
    let assert_the_picture_holds_the_seed = |why: &str| {
        let pixels = every_pixel_of(sandbox, picture.texture(), 64);
        for (pixel_index, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
            for (channel, (got, want)) in pixel.iter().zip(SEED_RGBA).enumerate() {
                assert!(
                    got.abs_diff(want) <= 1,
                    "pixel {pixel_index} channel {channel} is {got}, want {want}: {why}"
                );
            }
        }
    };
    // The engine holds the transient, and the GPU has run the list that made
    // it hold it, before the GPU is held back: a later list waits on nothing
    // an earlier one still has in flight.
    run_ok(sandbox, &set_up.registry, drawing_through("between"));
    assert_the_picture_holds_the_seed("the list run before the GPU is held back");
    let answered_while_held_back = |list: EscalateRequest| {
        let gate = std::sync::Arc::new(
            HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
        );
        sandbox
            .host_inner()
            .hold_the_next_pass_list_back_until(std::sync::Arc::clone(&gate), 1);
        let mut gpu = GpuLetGoOnDrop {
            host_device: &host_device,
            timeline: &gate,
            let_go: false,
        };
        sandbox
            .host_inner()
            .wait_on_a_batchs_submission_at_most(Some(A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER));
        let waits_before = sandbox.host_inner().counted_host_waits_on_gpu_work_count();
        let response = answered(sandbox, &set_up.registry, list);
        let waited = sandbox.host_inner().counted_host_waits_on_gpu_work_count() - waits_before;
        sandbox
            .host_inner()
            .wait_on_a_batchs_submission_at_most(None);
        gpu.let_go();
        gpu.drain();
        (response, waited)
    };

    let (through_the_transient, waited) = answered_while_held_back(drawing_through("between"));
    assert!(
        matches!(through_the_transient, EscalateResponse::Ok(_)),
        "the list drawing through a transient was not answered at its submit: \
         {through_the_transient:?}"
    );
    assert_eq!(
        waited, 0,
        "the list drawing through a transient waited on the GPU"
    );
    assert_the_picture_holds_the_seed("the list answered at its submit, once let go");

    let (through_a_crossing_texture, _) =
        answered_while_held_back(drawing_through("at-its-submit-crossing"));
    assert_the_batch_waited_on_the_gpu_while_held_back(
        through_a_crossing_texture,
        "the list handed off a texture another process may import, which carries no completion \
         timeline, before the GPU drew it",
    );
}
