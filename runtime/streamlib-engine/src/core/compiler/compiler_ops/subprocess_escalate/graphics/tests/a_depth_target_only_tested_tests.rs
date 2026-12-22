// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Draws that test against a depth another draw wrote and write none of
//! their own, with a pass that samples it between them.

use super::kept_and_several_color_target_tests::{
    full_screen_triangle_at_depth, solid_color_fragment,
};
use super::*;

const SIDE: u32 = 64;

const CLEARED: [u8; 4] = [0; 4];
const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

/// Paints white where the sampled depth is the far plane, and red where
/// something nearer was drawn.
const NEARER_THAN_THE_FAR_PLANE_SLANG: &str = "\
[[vk::binding(0, 0)]] Sampler2D<float> sampled;
float4 main(float4 fragment_position : SV_Position) : SV_Target {
    float depth = sampled.SampleLevel(fragment_position.xy / 64.0, 0);
    return depth < 0.99 ? float4(1.0, 0.0, 0.0, 1.0) : float4(1.0, 1.0, 1.0, 1.0);
}
";

/// A kernel painting `rgba` over its whole target at depth `z`, behind a
/// `less` test, writing its depth where `writes_depth` says so.
fn kernel_at_depth(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    label: &str,
    rgba: [u8; 4],
    z: f32,
    writes_depth: bool,
) -> String {
    let mut request = register_from_slang(label, &solid_color_fragment(rgba));
    request.vertex_source = full_screen_triangle_at_depth(z);
    depth_tested_with(
        &mut request.pipeline_state,
        EscalateRequestRegisterGraphicsKernelPipelineStateDepthCompareOp::Less,
    );
    request.pipeline_state.depth_write = writes_depth;
    register_graphics_kernel_or_panic(sandbox, registry, request).handle_id
}

/// Nothing one of these passes draws changes what another finds: each test
/// and the sample all see the first draw's depth.
///
/// Fail-without-fix: store the depth of the draws that only test it as
/// though they wrote it, and synchronization validation finds the store
/// racing the sample before it.
#[test]
fn draws_that_only_test_a_depth_and_a_pass_that_samples_it_all_find_what_was_written() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("draws_that_only_test_a_depth: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let near = kernel_at_depth(&sandbox, &registry, "near", RED, 0.3, true);
    let middle = kernel_at_depth(&sandbox, &registry, "middle", GREEN, 0.6, false);
    let far = kernel_at_depth(&sandbox, &registry, "far", BLUE, 0.8, false);
    let sampling = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang("sampling", NEARER_THAN_THE_FAR_PLANE_SLANG),
    )
    .handle_id;

    let depth = sandbox
        .escalate(|full| {
            let depth = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(SIDE, SIDE, TextureFormat::Depth32Float)
                    .with_usage(TextureUsages::DEPTH_ATTACHMENT | TextureUsages::TEXTURE_BINDING),
            )?;
            full.register_texture("only-tested-depth", depth.texture().clone());
            Ok(depth)
        })
        .expect("a depth target passes can sample");
    let colors = ["near", "middle", "sampled", "far"].map(|what| {
        registered_color_and_depth_targets(
            &sandbox,
            &format!("{what}-color"),
            &format!("{what}-unused-depth"),
            SIDE,
            SIDE,
        )
    });

    let over = |kernel_id: &str, color: &str| {
        let mut run = make_run_req("", kernel_id, color);
        run.extent_width = SIDE;
        run.extent_height = SIDE;
        run
    };
    let mut draws_near = over(&near, "near-color");
    draws_near.depth_target_uuid = Some("only-tested-depth".to_string());
    draws_near.scissor = Some(EscalateRequestDrawPassScissor {
        x: 0,
        y: 0,
        width: SIDE / 2,
        height: SIDE,
    });
    let testing = |kernel_id: &str, color: &str| {
        let mut run = over(kernel_id, color);
        run.depth_target_uuid = Some("only-tested-depth".to_string());
        run.keep_depth_target = true;
        run
    };
    let mut samples = over(&sampling, "sampled-color");
    samples.bindings = vec![DrawBindingUnderTest {
        element: 0,
        kind: EscalateGraphicsBindingKind::SampledTexture,
        name: "sampled".to_string(),
        surface_uuid: "only-tested-depth".to_string(),
    }];
    let response = answered(
        &sandbox,
        &registry,
        batch_of(
            "only-tested",
            vec![
                draws_near,
                testing(&middle, "middle-color"),
                samples,
                testing(&far, "far-color"),
            ],
        ),
    );
    assert!(
        matches!(response, EscalateResponse::Ok(_)),
        "the batch failed: {response:?}"
    );

    let halves = colors.each_ref().map(|(color, _)| {
        let pixels = every_pixel_of(&sandbox, color.texture(), SIDE);
        let row = &pixels.as_chunks::<4>().0[..SIDE as usize];
        (row[0], row[SIDE as usize - 1])
    });
    assert_eq!(
        halves,
        [
            (RED, CLEARED),
            (CLEARED, GREEN),
            (RED, [255; 4]),
            (CLEARED, BLUE),
        ],
        "the left and right of the near draw, the middle one, the sample and the far one"
    );
    drop(depth);
}
