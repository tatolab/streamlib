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
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestExportedTexture, EscalateRequestHistoryView, EscalateRequestPassListResource,
    EscalateRequestTemporalHistoryView, EscalateRequestTextureHeldByTheEngine,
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
