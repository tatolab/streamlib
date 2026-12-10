// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Draws whose shaders keep their values in a uniform buffer: the draw fills
//! it from its own bytes, by the name the shaders give it, and is refused when
//! it leaves one out, names one the shaders do not declare, or fills one with
//! fewer bytes than it holds.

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
        .expect("a colour target");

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
            Ok(readback.wait_and_read(ticket, 2_000_000_000)?.to_vec())
        })
        .expect("the colour target reads back");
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
