// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::uniform_block_sizes;
use crate::core::rhi::{ShaderCompilationTargetStage, SlangShaderSourceCompiler};

fn fragment_spirv(source: &str) -> std::sync::Arc<[u8]> {
    SlangShaderSourceCompiler::new()
        .compile_or_reuse(
            source,
            ShaderCompilationTargetStage::Fragment,
            "main",
            "uniform-block-sizes",
        )
        .expect("the shader compiles")
}

#[test]
fn a_cbuffer_spans_its_members_as_its_layout_places_them() {
    // std140: the matrix takes 64 bytes, the float sits at 64, the float3 starts the next
    // 16-byte row at 80, the int follows it at 92, and the array's two floats take a 16-byte
    // row each from 96.
    let spirv = fragment_spirv(
        r#"
        cbuffer values
        {
            float4x4 placement;
            float strength;
            float3 tint;
            int count;
            float weights[2];
        };
        float4 main() : SV_Target
        {
            return float4(tint * strength * weights[1] + placement[0].xyz, float(count));
        }
        "#,
    );

    let sizes = uniform_block_sizes(&spirv).expect("the layout reads");

    assert_eq!(
        sizes.values().copied().collect::<Vec<_>>(),
        vec![96 + 2 * 16]
    );
}

#[test]
fn each_uniform_buffer_is_sized_by_its_own_binding_and_a_shader_with_none_has_none() {
    let spirv = fragment_spirv(
        r#"
        [[vk::binding(3)]] cbuffer first { float4 colour; };
        [[vk::binding(5)]] cbuffer second { float scale; float3 offset; };
        float4 main() : SV_Target { return colour * scale + float4(offset, 0.0); }
        "#,
    );
    let sizes = uniform_block_sizes(&spirv).expect("the layout reads");
    assert_eq!(sizes.get(&3), Some(&16));
    assert_eq!(sizes.get(&5), Some(&28));

    let none = fragment_spirv("float4 main() : SV_Target { return float4(1.0, 0.0, 0.0, 1.0); }");
    assert!(
        uniform_block_sizes(&none)
            .expect("the layout reads")
            .is_empty()
    );
}
