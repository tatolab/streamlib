// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The textures a list names that the engine holds for it: the frame of a
//! node output pool it picks for an export, a transient, and the two textures
//! of a temporal history; and one texture a list names under two surface ids.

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
    EscalateRequestAcquireTexture, EscalateRequestExportedTexture, EscalateRequestHistoryView,
    EscalateRequestPassListResource, EscalateRequestTemporalHistoryView,
    EscalateRequestTextureHeldByTheEngine,
};

/// `request` with each resource named by a stand-in of `held` named instead as
/// the resource the stand-in stands for.
fn with_the_engine_holding(
    request: EscalateRequest,
    held: &[(&str, EscalateRequestPassListResource)],
) -> EscalateRequest {
    let EscalateRequest::RunPasses(mut list) = request else {
        unreachable!("a list under test is a run_passes op")
    };
    for resource in &mut list.resources {
        if let EscalateRequestPassListResource::SurfaceId(surface_id) = resource
            && let Some((_, stands_for)) = held.iter().find(|(stand_in, _)| stand_in == surface_id)
        {
            *resource = stands_for.clone();
        }
    }
    EscalateRequest::RunPasses(list)
}

/// A 64² texture a draw renders into and a later draw samples, as the wire
/// names one.
fn a_drawn_and_sampled_texture(name: &str) -> EscalateRequestTextureHeldByTheEngine {
    EscalateRequestTextureHeldByTheEngine {
        name: name.to_string(),
        width: 64,
        height: 64,
        format: "rgba8_unorm".to_string(),
        usage: vec![
            "render_attachment".to_string(),
            "texture_binding".to_string(),
        ],
    }
}

fn an_export_through(output_pool_key: &str) -> EscalateRequestPassListResource {
    EscalateRequestPassListResource::Export(EscalateRequestExportedTexture {
        output_pool_key: output_pool_key.to_string(),
        rotation_depth: 2,
        width: 64,
        height: 64,
        format: "rgba8_unorm".to_string(),
        usage: vec![
            "render_attachment".to_string(),
            "texture_binding".to_string(),
        ],
    })
}

fn the_history_view(
    name: &str,
    view: EscalateRequestHistoryView,
) -> EscalateRequestPassListResource {
    let texture = a_drawn_and_sampled_texture(name);
    EscalateRequestPassListResource::History(EscalateRequestTemporalHistoryView {
        name: texture.name,
        width: texture.width,
        height: texture.height,
        format: texture.format,
        usage: texture.usage,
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
                    EscalateRequestPassListResource::Transient(a_drawn_and_sampled_texture(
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
                the_history_view("trail", EscalateRequestHistoryView::Previous),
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
        &texture.format,
        &texture.usage,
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

/// A transient declared in a new shape is let go of by the escalate holding
/// its replacement, and gives up its registrations even where that escalate
/// then fails, as one whose device wait fails does: nothing resolves it by its
/// id any more.
///
/// Mental-revert: answering the escalate's failure before releasing what it
/// let go of leaves the old texture registered in the parent's texture cache,
/// one more leaked registration each time.
#[test]
fn a_transient_let_go_of_by_a_failed_escalate_gives_up_its_registrations() {
    let Some(set_up) = inverting_set_up("let-go") else {
        println!("a_transient_let_go_of_by_a_failed_escalate: no GPU — skipping");
        return;
    };
    let the_transient_of_width = |width| {
        EscalateRequestPassListResource::Transient(EscalateRequestTextureHeldByTheEngine {
            width,
            height: width,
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
    let let_go_of = set_up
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
            .producer_registered_texture_for_surface_id(&let_go_of)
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
            .producer_registered_texture_for_surface_id(&let_go_of)
            .is_none(),
        "the transient let go of is no longer registered in the parent's texture cache"
    );
    assert_eq!(
        set_up
            .registry
            .locked_one_off_acquisitions_held_for_the_helper()
            .held_count(),
        1,
        "the transient's replacement is held in its place"
    );
}

/// A texture the engine holds for a node's lists never leaves the parent: it
/// takes no cross-process flavor and no timeline pair, the parent's texture
/// cache resolves it by its id, and letting go of it sends the surface-share
/// service no release, while letting go of a texture a helper acquired does.
///
/// Mental-revert: allocating it as a texture a helper receives takes an
/// exportable flavor and a timeline pair where the device has them, and
/// refuses it outright where the device exports no DMA-BUF and the format
/// cannot cross as OPAQUE_FD; holding it as a texture a helper acquired sends
/// the surface-share service a release of an id it never checked in.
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
    let RegisteredHandle::Texture {
        texture,
        produce_done,
        consume_done,
        ..
    } = &held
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
    assert!(
        sandbox
            .host_inner()
            .producer_registered_texture_for_surface_id(&handle_id)
            .is_some(),
        "the parent's texture cache resolves it by its id"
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
