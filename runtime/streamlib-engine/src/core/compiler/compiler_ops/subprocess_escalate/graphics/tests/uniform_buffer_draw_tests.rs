// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Draws whose shaders keep their values in a uniform buffer: the draw fills
//! it from its own bytes, by the name the shaders give it, and is refused when
//! it leaves one out, names one the shaders do not declare, or fills one with
//! fewer bytes than it holds.

use crate::core::compiler::compiler_ops::subprocess_escalate::registered_texture_readback_test_fixture::A_TEST_READBACK_WAITS_AT_MOST_NS;
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestRunGraphicsDrawUniformBuffer;

/// Reads a `cbuffer` of mixed members, laid out as std140 places them: the
/// matrix over bytes 0..64, `strength` at 64, `tint` at 80, `count` at 92 and
/// the array's elements at 96 and 112.
const UNIFORM_VALUES_FRAGMENT_SLANG: &str = "\
cbuffer values
{
    float4x4 placement;
    float strength;
    float3 tint;
    int count;
    float weights[2];
};
float4 main(float4 position : SV_Position) : SV_Target {
    return float4(tint.x * strength, tint.y + weights[1], placement[3][0], float(count) / 255.0);
}
";

/// The bytes of `values`: every element of the matrix 0.25, so the element
/// read does not depend on its order; `strength` 0.5; `tint` (0.8, 0.25, 0);
/// `count` 128; the array (0, 0.5).
fn the_values_bytes() -> Vec<u8> {
    let mut bytes = vec![0u8; 128];
    let mut put = |offset: usize, value: [u8; 4]| bytes[offset..offset + 4].copy_from_slice(&value);
    for element in 0..16 {
        put(element * 4, 0.25f32.to_le_bytes());
    }
    put(64, 0.5f32.to_le_bytes());
    put(80, 0.8f32.to_le_bytes());
    put(84, 0.25f32.to_le_bytes());
    put(92, 128i32.to_le_bytes());
    put(112, 0.5f32.to_le_bytes());
    bytes
}

fn values_filled_with(bytes: &[u8]) -> Vec<EscalateRequestRunGraphicsDrawUniformBuffer> {
    vec![EscalateRequestRunGraphicsDrawUniformBuffer {
        name: "values".to_string(),
        bytes_hex: hex_of(bytes),
    }]
}

#[test]
fn a_draw_fills_the_uniform_buffer_its_shader_reads_from_its_own_bytes() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_draw_fills_the_uniform_buffer: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let kernel_id = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang("reg-uniforms", UNIFORM_VALUES_FRAGMENT_SLANG),
    )
    .handle_id;
    let target = sandbox
        .escalate(|full| {
            let target = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(8, 8, TextureFormat::Rgba8Unorm)
                    .with_usage(TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC),
            )?;
            full.register_texture("uniforms-target", target.texture().clone());
            Ok(target)
        })
        .expect("a color target");

    let mut run = make_run_req("run-uniforms", &kernel_id, "uniforms-target");
    run.extent_width = 8;
    run.extent_height = 8;
    run.uniform_buffers = values_filled_with(&the_values_bytes());
    match draw(&sandbox, &registry, run) {
        EscalateResponse::Ok(_) => {}
        other => panic!("the draw failed: {other:?}"),
    }

    let rendered = sandbox
        .escalate(|full| {
            let readback =
                full.create_texture_readback("uniforms-readback", 8, 8, TextureFormat::Rgba8Unorm)?;
            let ticket = readback.submit(
                target.texture(),
                crate::core::rhi::TextureSourceLayout::ColorAttachment,
            )?;
            Ok(readback
                .wait_and_read(ticket, A_TEST_READBACK_WAITS_AT_MOST_NS)?
                .to_vec())
        })
        .expect("the color target reads back");
    // 0.8 × 0.5, 0.25 + 0.5, 0.25 and 128 / 255, each in eight bits.
    let expected = [102u8, 191, 64, 128];
    for (index, pixel) in rendered.as_chunks::<4>().0.iter().enumerate() {
        let off_by = pixel
            .iter()
            .zip(expected)
            .map(|(got, want)| got.abs_diff(want))
            .max();
        assert!(
            off_by <= Some(1),
            "pixel {index} read {pixel:?}, not {expected:?}"
        );
    }
    drop(target);
}

#[test]
fn a_draw_that_leaves_out_misnames_or_underfills_a_uniform_buffer_is_refused_naming_it() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_draw_that_leaves_out_a_uniform_buffer: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let kernel_id = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang("reg-uniform-refusals", UNIFORM_VALUES_FRAGMENT_SLANG),
    )
    .handle_id;
    let refusal_of = |uniform_buffers: Vec<EscalateRequestRunGraphicsDrawUniformBuffer>| {
        let mut run = make_run_req("run-uniform-refusal", &kernel_id, "never-drawn");
        run.uniform_buffers = uniform_buffers;
        match draw(&sandbox, &registry, run) {
            EscalateResponse::Err(err) => err.message,
            other => panic!("the draw was not refused: {other:?}"),
        }
    };

    let left_out = refusal_of(Vec::new());
    assert!(
        left_out.contains("uniform buffer `values` was not filled"),
        "got: {left_out}"
    );

    let mut misnamed = values_filled_with(&the_values_bytes());
    misnamed.push(EscalateRequestRunGraphicsDrawUniformBuffer {
        name: "lights".to_string(),
        bytes_hex: hex_of(&[0; 16]),
    });
    let misnamed = refusal_of(misnamed);
    assert!(
        misnamed.contains("uniform buffer `lights` is not one this kernel declares")
            && misnamed.contains("`values`"),
        "got: {misnamed}"
    );

    let underfilled = refusal_of(values_filled_with(&the_values_bytes()[..100]));
    assert!(
        underfilled.contains("uniform buffer `values` holds 128 bytes")
            && underfilled.contains("filled 100"),
        "got: {underfilled}"
    );
}

/// An 8×8 color target registered under `surface_id`, held for the test.
fn registered_target(
    sandbox: &GpuContextLimitedAccess,
    surface_id: &str,
) -> crate::core::context::PooledTextureHandle {
    sandbox
        .escalate(|full| {
            let target = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(8, 8, TextureFormat::Rgba8Unorm)
                    .with_usage(TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC),
            )?;
            full.register_texture(surface_id, target.texture().clone());
            Ok(target)
        })
        .expect("a color target")
}

/// The first pixel `target` holds.
fn first_pixel_of(
    sandbox: &GpuContextLimitedAccess,
    target: &crate::core::context::PooledTextureHandle,
) -> [u8; 4] {
    sandbox
        .escalate(|full| {
            let readback =
                full.create_texture_readback("uniforms-pixel", 8, 8, TextureFormat::Rgba8Unorm)?;
            let ticket = readback.submit(
                target.texture(),
                crate::core::rhi::TextureSourceLayout::ColorAttachment,
            )?;
            let pixels = readback.wait_and_read(ticket, A_TEST_READBACK_WAITS_AT_MOST_NS)?;
            Ok([pixels[0], pixels[1], pixels[2], pixels[3]])
        })
        .expect("the color target reads back")
}

/// A draw of `kernel_id` into `surface_id`, filling `values` with `bytes`.
fn a_draw_filling(kernel_id: &str, surface_id: &str, bytes: &[u8]) -> DrawRequest {
    let mut run = make_run_req("run-uniforms-again", kernel_id, surface_id);
    run.extent_width = 8;
    run.extent_height = 8;
    run.uniform_buffers = values_filled_with(bytes);
    run
}

fn assert_reads(pixel: [u8; 4], expected: [u8; 4], what: &str) {
    let off_by = pixel
        .iter()
        .zip(expected)
        .map(|(got, want)| got.abs_diff(want))
        .max();
    assert!(
        off_by <= Some(1),
        "{what}: read {pixel:?}, not {expected:?}"
    );
}

#[test]
fn a_second_draw_through_the_same_slot_reads_its_own_bytes_and_longer_bytes_too() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_second_draw_through_the_same_slot: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let kernel_id = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang("reg-uniforms-again", UNIFORM_VALUES_FRAGMENT_SLANG),
    )
    .handle_id;
    let target = registered_target(&sandbox, "uniforms-again-target");

    let response = draw(
        &sandbox,
        &registry,
        a_draw_filling(&kernel_id, "uniforms-again-target", &the_values_bytes()),
    );
    assert!(matches!(response, EscalateResponse::Ok(_)), "{response:?}");
    assert_reads(
        first_pixel_of(&sandbox, &target),
        [102, 191, 64, 128],
        "the first draw",
    );

    // `strength` 1.0 now: the red channel doubles.
    let mut stronger = the_values_bytes();
    stronger[64..68].copy_from_slice(&1.0f32.to_le_bytes());
    let response = draw(
        &sandbox,
        &registry,
        a_draw_filling(&kernel_id, "uniforms-again-target", &stronger),
    );
    assert!(matches!(response, EscalateResponse::Ok(_)), "{response:?}");
    assert_reads(
        first_pixel_of(&sandbox, &target),
        [204, 191, 64, 128],
        "the second draw, reusing the slot's buffer",
    );

    // Longer than the block, so the slot's buffer is made again; `count` 64 now.
    let mut longer = the_values_bytes();
    longer[92..96].copy_from_slice(&64i32.to_le_bytes());
    longer.extend([0u8; 256]);
    let response = draw(
        &sandbox,
        &registry,
        a_draw_filling(&kernel_id, "uniforms-again-target", &longer),
    );
    assert!(matches!(response, EscalateResponse::Ok(_)), "{response:?}");
    assert_reads(
        first_pixel_of(&sandbox, &target),
        [102, 191, 64, 64],
        "the third draw, into a grown buffer",
    );
    drop(target);
}

/// Reads its `cbuffer` the other way round from `UNIFORM_VALUES_FRAGMENT_SLANG`.
const OTHER_UNIFORM_VALUES_FRAGMENT_SLANG: &str = "\
cbuffer values
{
    float4 color;
};
float4 main(float4 position : SV_Position) : SV_Target {
    return color.wzyx;
}
";

#[test]
fn a_batch_of_two_kernels_fills_each_ones_uniform_buffer_from_its_own_draw() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_batch_of_two_kernels_fills_each_ones_uniform_buffer: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let first = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang("reg-uniforms-first", UNIFORM_VALUES_FRAGMENT_SLANG),
    )
    .handle_id;
    let second = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang("reg-uniforms-second", OTHER_UNIFORM_VALUES_FRAGMENT_SLANG),
    )
    .handle_id;
    let first_target = registered_target(&sandbox, "uniforms-first-target");
    let second_target = registered_target(&sandbox, "uniforms-second-target");
    let color: Vec<u8> = [0.25f32, 0.5, 0.75, 1.0]
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect();

    let response = handle_escalate_op(
        &sandbox,
        &registry,
        &WhatAHelperPlacedNodeReaches::default(),
        batch_of(
            "run-uniforms-batch",
            vec![
                a_draw_filling(&first, "uniforms-first-target", &the_values_bytes()),
                a_draw_filling(&second, "uniforms-second-target", &color),
            ],
        ),
    )
    .expect("must produce a response");
    assert!(matches!(response, EscalateResponse::Ok(_)), "{response:?}");

    assert_reads(
        first_pixel_of(&sandbox, &first_target),
        [102, 191, 64, 128],
        "the first kernel",
    );
    assert_reads(
        first_pixel_of(&sandbox, &second_target),
        [255, 191, 128, 64],
        "the second kernel",
    );
    drop((first_target, second_target));
}

/// Reads two elements of a `float4x4` either side of its diagonal.
const MATRIX_ELEMENTS_FRAGMENT_SLANG: &str = "\
cbuffer values
{
    float4x4 placement;
};
float4 main(float4 position : SV_Position) : SV_Target {
    return float4(placement[0][1], placement[1][0], 0.0, 1.0);
}
";

#[test]
fn a_matrix_in_a_cbuffer_is_read_row_by_row_from_its_bytes() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_matrix_in_a_cbuffer_is_read_row_by_row: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let kernel_id = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang("reg-uniform-matrix", MATRIX_ELEMENTS_FRAGMENT_SLANG),
    )
    .handle_id;
    let target = registered_target(&sandbox, "uniform-matrix-target");
    // Element k of the 16 floats, in byte order, holds k / 16.
    let bytes: Vec<u8> = (0..16)
        .flat_map(|k| (k as f32 / 16.0).to_le_bytes())
        .collect();

    let response = draw(
        &sandbox,
        &registry,
        a_draw_filling(&kernel_id, "uniform-matrix-target", &bytes),
    );
    assert!(matches!(response, EscalateResponse::Ok(_)), "{response:?}");

    // Row 0, column 1 is the second float; row 1, column 0 the fifth.
    assert_reads(
        first_pixel_of(&sandbox, &target),
        [16, 64, 0, 255],
        "placement[0][1] and placement[1][0]",
    );
    drop(target);
}
