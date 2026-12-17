// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A volume texture: acquired with its depth, each slice drawn into through
//! its own view, and sampled in three dimensions as a `Sampler3D`, the way a
//! color transform's 3D lookup table is filled and read.

use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestAcquireTexture, EscalateRequestAcquireTextureShape,
};

/// The slices of the volume, and the width and height of each.
const DEPTH: u32 = 4;
const SIDE: u32 = 4;

/// Paints every pixel of a slice the slice's own shade: red `slice * 60`.
const PAINT_THE_SLICE_FRAGMENT_SLANG: &str = "\
struct Slice { uint index; };
[[vk::push_constant]] ConstantBuffer<Slice> slice;
float4 main(float4 fragment_position : SV_Position) : SV_Target {
    return float4(float(slice.index * 60u) / 255.0, 0.0, 0.0, 1.0);
}
";

/// Reads the volume at the middle of slice `x` for column `x` of the target.
const READ_EACH_SLICE_FRAGMENT_SLANG: &str = "\
[[vk::binding(0, 0)]] Sampler3D volume;
float4 main(float4 fragment_position : SV_Position) : SV_Target {
    float slice = (floor(fragment_position.x) + 0.5) / 4.0;
    return volume.SampleLevel(float3(0.5, 0.5, slice), 0.0);
}
";

fn acquire_volume(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    depth: Option<u32>,
    shape: Option<EscalateRequestAcquireTextureShape>,
) -> EscalateResponse {
    answered(
        sandbox,
        registry,
        EscalateRequest::AcquireTexture(EscalateRequestAcquireTexture {
            depth,
            request_id: "acquire-volume".to_string(),
            width: SIDE,
            height: SIDE,
            format: "rgba8_unorm".to_string(),
            mip_level_count: None,
            texture_shape: shape,
            node_output_pool: None,
            copied_into_by_a_frame_program: false,
            stays_in_the_node: false,
            usage: vec![
                "texture_binding".to_string(),
                "render_attachment".to_string(),
            ],
        }),
    )
}

#[test]
fn each_slice_of_a_volume_is_drawn_into_and_read_back_in_three_dimensions() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("each_slice_of_a_volume: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let volume = match acquire_volume(
        &sandbox,
        &registry,
        Some(DEPTH),
        Some(EscalateRequestAcquireTextureShape::Volume),
    ) {
        EscalateResponse::Ok(ok) => ok.handle_id,
        other => panic!("acquiring a volume failed: {other:?}"),
    };
    let mut paint = register_from_slang("reg-paint-slice", PAINT_THE_SLICE_FRAGMENT_SLANG);
    paint.push_constant_size = 4;
    paint.push_constant_stages = 2;
    let paint_id = register_graphics_kernel_or_panic(&sandbox, &registry, paint).handle_id;
    for slice in 0..DEPTH {
        let mut run = make_run_req(&format!("paint-{slice}"), &paint_id, &volume);
        run.color_target_array_layers = vec![slice];
        run.extent_width = SIDE;
        run.extent_height = SIDE;
        run.push_constants_hex = hex_of(&slice.to_le_bytes());
        let response = draw(&sandbox, &registry, run);
        assert!(
            matches!(response, EscalateResponse::Ok(_)),
            "painting slice {slice} failed: {response:?}"
        );
    }

    let read_id = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang("reg-read-volume", READ_EACH_SLICE_FRAGMENT_SLANG),
    )
    .handle_id;
    let (target, _depth_target) =
        registered_color_and_depth_targets(&sandbox, "volume-read", "volume-read-depth", DEPTH, 1);
    let mut run = make_run_req("read-volume", &read_id, "volume-read");
    run.bindings = vec![DrawBindingUnderTest {
        element: 0,
        kind: EscalateGraphicsBindingKind::SampledTexture,
        name: "volume".to_string(),
        surface_uuid: volume.clone(),
    }];
    run.extent_width = DEPTH;
    run.extent_height = DEPTH;
    let response = draw(&sandbox, &registry, run);
    assert!(
        matches!(response, EscalateResponse::Ok(_)),
        "reading the volume failed: {response:?}"
    );
    let rendered = every_pixel_of(&sandbox, target.texture(), DEPTH);
    for (pixel_index, pixel) in rendered.as_chunks::<4>().0.iter().enumerate() {
        let slice = pixel_index as u32 % DEPTH;
        assert_eq!(
            pixel[0] as u32,
            slice * 60,
            "pixel {pixel_index} reads the middle of slice {slice}"
        );
    }
}

#[test]
fn a_volume_without_its_depth_and_a_depth_without_a_volume_are_refused() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_volume_without_its_depth: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let no_depth = refusal_message(acquire_volume(
        &sandbox,
        &registry,
        None,
        Some(EscalateRequestAcquireTextureShape::Volume),
    ));
    assert!(no_depth.contains("names its depth"), "{no_depth}");
    let no_volume = refusal_message(acquire_volume(&sandbox, &registry, Some(DEPTH), None));
    assert!(
        no_volume.contains("this texture is no volume"),
        "{no_volume}"
    );
}

/// A volume of one slice is still drawn through a 2D view of that slice, never
/// its whole 3D view, which no pass may draw into.
#[test]
fn a_volume_of_one_slice_is_drawn_into_through_a_view_of_the_slice() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_volume_of_one_slice: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let volume = match acquire_volume(
        &sandbox,
        &registry,
        Some(1),
        Some(EscalateRequestAcquireTextureShape::Volume),
    ) {
        EscalateResponse::Ok(ok) => ok.handle_id,
        other => panic!("acquiring a one-slice volume failed: {other:?}"),
    };
    let mut paint = register_from_slang("reg-paint-one-slice", PAINT_THE_SLICE_FRAGMENT_SLANG);
    paint.push_constant_size = 4;
    paint.push_constant_stages = 2;
    let paint_id = register_graphics_kernel_or_panic(&sandbox, &registry, paint).handle_id;
    let mut run = make_run_req("paint-the-one-slice", &paint_id, &volume);
    run.color_target_array_layers = vec![0];
    run.extent_width = SIDE;
    run.extent_height = SIDE;
    run.push_constants_hex = hex_of(&1u32.to_le_bytes());
    let response = draw(&sandbox, &registry, run);
    assert!(
        matches!(response, EscalateResponse::Ok(_)),
        "painting the one slice failed: {response:?}"
    );
}
