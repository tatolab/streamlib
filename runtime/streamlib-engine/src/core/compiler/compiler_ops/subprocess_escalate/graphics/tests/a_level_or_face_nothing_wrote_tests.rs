// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One mip level or cube face written by one pass list, and another, which
//! nothing wrote, kept or filled from by the next.

use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::pass_lists::one_pass_lists_for_tests::{a_copy_of, a_mip_chain_fill_of};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestKernelSampler, EscalateRequestKernelSamplerAddress,
    EscalateRequestKernelSamplerFilter, EscalateRequestKernelSamplerMipmap,
};
use crate::core::context::{SurfaceExportStagingResidency, TextureAccessLeft};
use crate::core::rhi::TextureDescriptor;

/// The side of the texture's first level.
const SIDE: u32 = 32;

const WHITE_FRAGMENT_SLANG: &str = "\
float4 main(float4 fragment_position : SV_Position) : SV_Target {
    return float4(1.0, 1.0, 1.0, 1.0);
}
";

/// Paints the four leftmost columns and leaves the rest alone.
const LEFT_EDGE_FRAGMENT_SLANG: &str = "\
float4 main(float4 fragment_position : SV_Position) : SV_Target {
    if (fragment_position.x > 4.0) {
        discard;
    }
    return float4(1.0, 1.0, 1.0, 1.0);
}
";

const SAMPLE_THE_MIDDLE_OF_LEVEL_1_SLANG: &str = "\
[[vk::binding(0, 0)]] Sampler2D sampled;
float4 main(float4 fragment_position : SV_Position) : SV_Target {
    return sampled.SampleLevel(float2(0.5, 0.5), 1.0);
}
";

const SAMPLE_THE_MIDDLE_OF_FACE_1_SLANG: &str = "\
[[vk::binding(0, 0)]] SamplerCube sampled;
float4 main(float4 fragment_position : SV_Position) : SV_Target {
    return sampled.SampleLevel(float3(-1.0, 0.0, 0.0), 0.0);
}
";

/// One mip level of one layer of a target.
#[derive(Clone, Copy)]
struct LevelAndLayer {
    level: u32,
    layer: u32,
}

const LEVEL_0: LevelAndLayer = LevelAndLayer { level: 0, layer: 0 };
const LEVEL_1: LevelAndLayer = LevelAndLayer { level: 1, layer: 0 };
const FACE_1: LevelAndLayer = LevelAndLayer { level: 0, layer: 1 };

/// Draw `kernel_id` over the whole of `drawn`, over what it holds where
/// `keeps` says so.
fn drawn_into(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    (kernel_id, surface_id): (&str, &str),
    drawn: LevelAndLayer,
    keeps: bool,
) {
    let mut run = make_run_req("draw", kernel_id, surface_id);
    run.color_target_mip_levels = vec![drawn.level];
    run.color_target_array_layers = vec![drawn.layer];
    run.keep_color_targets = vec![keeps];
    run.extent_width = SIDE >> drawn.level;
    run.extent_height = SIDE >> drawn.level;
    let response = draw(sandbox, registry, run);
    assert!(
        matches!(response, EscalateResponse::Ok(_)),
        "drawing into level {} of layer {} failed: {response:?}",
        drawn.level,
        drawn.layer
    );
}

fn kernel_of(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    label: &str,
    fragment_source: &str,
) -> String {
    register_graphics_kernel_or_panic(
        sandbox,
        registry,
        register_from_slang(label, fragment_source),
    )
    .handle_id
}

/// What happens to a texture between the two lists that draw into it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BetweenTheLists {
    Nothing,
    /// A node's `read()` of it, which copies its first level out.
    ItIsReadOut,
}

/// The middle of `kept`, once one list drew into level 0 of layer 0 and the
/// next into the left edge of `kept`, keeping what it held, over a texture
/// whose memory held white already and which nothing had written.
fn middle_of_the_one_kept(
    sandbox: &GpuContextLimitedAccess,
    described: &TextureDescriptor,
    kept: LevelAndLayer,
    sampling_the_middle_of_it: &str,
    between: BetweenTheLists,
) -> [u8; 4] {
    let registry = EscalateHandleRegistry::new();
    let texture = sandbox
        .escalate(|full| full.host_inner().device().create_texture_local(described))
        .expect("a texture of several levels or faces");
    let register_as = |surface_id: &str| {
        sandbox
            .escalate(|full| {
                full.host_inner().register_texture_left_as(
                    surface_id,
                    texture.clone(),
                    TextureAccessLeft::never_written(),
                );
                Ok(())
            })
            .expect("the texture is registered");
    };
    let white = kernel_of(sandbox, &registry, "white", WHITE_FRAGMENT_SLANG);
    let left_edge = kernel_of(sandbox, &registry, "left-edge", LEFT_EDGE_FRAGMENT_SLANG);

    register_as("held-white");
    drawn_into(sandbox, &registry, (&white, "held-white"), kept, false);

    register_as("never-written");
    drawn_into(
        sandbox,
        &registry,
        (&white, "never-written"),
        LEVEL_0,
        false,
    );
    if between == BetweenTheLists::ItIsReadOut {
        sandbox
            .escalate(|full| {
                let gpu = full.host_inner();
                let staging = gpu.surface_export_staging(
                    "never-written",
                    SurfaceExportStagingResidency::HostVisible,
                )?;
                gpu.refill_surface_export_staging(&staging, "never-written")
            })
            .expect("its first level is read out");
    }
    drawn_into(
        sandbox,
        &registry,
        (&left_edge, "never-written"),
        kept,
        true,
    );

    let mut sampling = register_from_slang("sample", sampling_the_middle_of_it);
    // The sampler a kernel gets where it names none reads level 0 alone.
    sampling.samplers = vec![EscalateRequestKernelSampler {
        name: "sampled".to_string(),
        filter: EscalateRequestKernelSamplerFilter::Nearest,
        mipmap: EscalateRequestKernelSamplerMipmap::Nearest,
        address: EscalateRequestKernelSamplerAddress::ClampToEdge,
        anisotropy: 1,
    }];
    let sample = register_graphics_kernel_or_panic(sandbox, &registry, sampling).handle_id;
    let (target, _depth_target) =
        registered_color_and_depth_targets(sandbox, "middle", "middle-depth", 4, 4);
    let mut run = make_run_req("sample", &sample, "middle");
    run.bindings = vec![DrawBindingUnderTest {
        element: 0,
        kind: EscalateGraphicsBindingKind::SampledTexture,
        name: "sampled".to_string(),
        surface_uuid: "never-written".to_string(),
    }];
    run.extent_width = 4;
    run.extent_height = 4;
    let response = draw(sandbox, &registry, run);
    assert!(
        matches!(response, EscalateResponse::Ok(_)),
        "sampling the one kept failed: {response:?}"
    );
    every_pixel_of(sandbox, target.texture(), 4)
        .as_chunks::<4>()
        .0[0]
}

/// Fail-without-fix: hold one state for the whole image between lists, or have
/// a read of its first level count it as written whole, and the second list
/// loads the white the memory happened to hold.
#[test]
fn a_kept_level_or_face_nothing_wrote_starts_cleared_once_an_earlier_list_wrote_another() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_kept_level_or_face_nothing_wrote: no GPU — skipping");
        return;
    };
    let usage =
        TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC;
    let flat = TextureDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm).with_usage(usage);
    let two_levels = flat.clone().with_mip_level_count(2);
    let cube = flat.with_cube_faces();
    for (what, described, kept, sampling_the_middle_of_it) in [
        (
            "level 1",
            &two_levels,
            LEVEL_1,
            SAMPLE_THE_MIDDLE_OF_LEVEL_1_SLANG,
        ),
        ("face 1", &cube, FACE_1, SAMPLE_THE_MIDDLE_OF_FACE_1_SLANG),
    ] {
        for between in [BetweenTheLists::Nothing, BetweenTheLists::ItIsReadOut] {
            assert_eq!(
                middle_of_the_one_kept(
                    &sandbox,
                    described,
                    kept,
                    sampling_the_middle_of_it,
                    between
                ),
                [0; 4],
                "{what} starts from the value a target nothing wrote is cleared to"
            );
        }
    }
}

/// Fail-without-fix: take the layout a list sampled a texture of one level in
/// for a write of it, and the copy hands on pixels nothing wrote.
#[test]
fn a_texture_of_one_level_sampled_before_anything_wrote_it_is_not_copied_from() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_texture_of_one_level_sampled_before: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let described = TextureDescriptor::new(4, 4, TextureFormat::Rgba8Unorm).with_usage(
        TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC | TextureUsages::COPY_DST,
    );
    for surface_id in ["sampled-only", "destination"] {
        sandbox
            .escalate(|full| {
                let gpu = full.host_inner();
                let texture = gpu.device().create_texture_local(&described)?;
                gpu.register_texture_left_as(
                    surface_id,
                    texture,
                    TextureAccessLeft::never_written(),
                );
                Ok(())
            })
            .expect("a texture nothing wrote");
    }
    let sample = kernel_of(
        &sandbox,
        &registry,
        "sample-one-level",
        &SAMPLE_THE_MIDDLE_OF_LEVEL_1_SLANG.replace("1.0)", "0.0)"),
    );
    let _targets = registered_color_and_depth_targets(&sandbox, "seen", "seen-depth", 4, 4);
    let mut run = make_run_req("sample", &sample, "seen");
    run.bindings = vec![DrawBindingUnderTest {
        element: 0,
        kind: EscalateGraphicsBindingKind::SampledTexture,
        name: "sampled".to_string(),
        surface_uuid: "sampled-only".to_string(),
    }];
    run.extent_width = 4;
    run.extent_height = 4;
    let response = draw(&sandbox, &registry, run);
    assert!(
        matches!(response, EscalateResponse::Ok(_)),
        "a texture nothing wrote may be sampled: {response:?}"
    );

    let refusal = refusal_message(answered(
        &sandbox,
        &registry,
        a_copy_of("copy", "sampled-only", "destination"),
    ));
    assert!(
        refusal.contains("surface sampled-only has never been written"),
        "{refusal}"
    );
}

/// Fail-without-fix: count the whole chain as written once level 1 is, and
/// the fill reads a level 0 that holds nothing.
#[test]
fn a_chain_is_not_filled_from_a_level_0_nothing_wrote_though_an_earlier_list_wrote_level_1() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_chain_is_not_filled_from_a_level_0_nothing_wrote: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let described = TextureDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm)
        .with_mip_level_count(2)
        .with_usage(
            TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC | TextureUsages::COPY_DST,
        );
    sandbox
        .escalate(|full| {
            let gpu = full.host_inner();
            let chain = gpu.device().create_texture_local(&described)?;
            gpu.register_texture_left_as("chain", chain, TextureAccessLeft::never_written());
            Ok(())
        })
        .expect("a chain");
    let white = kernel_of(&sandbox, &registry, "white", WHITE_FRAGMENT_SLANG);
    drawn_into(&sandbox, &registry, (&white, "chain"), LEVEL_1, false);

    let refusal = refusal_message(answered(
        &sandbox,
        &registry,
        a_mip_chain_fill_of("fill", "chain"),
    ));
    assert!(
        refusal.contains("surface chain has never been written where the pass reads it, so its level 0 holds nothing"),
        "{refusal}"
    );
}
