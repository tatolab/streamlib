// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Dispatches whose shader traces rays inline through a top-level acceleration
//! structure, and the structures such a binding refuses.

use super::*;
use crate::vulkan::rhi::TlasInstanceDesc;

/// Casts one ray per pixel down `-Z` and paints what it finds: white for a
/// ray that hit the scene, black for one that missed.
const TRACE_ONE_INLINE_RAY_PER_PIXEL_SLANG: &str = "\
[[vk::binding(0, 0)]] RaytracingAccelerationStructure scene_geometry;
[[vk::binding(1, 0)]] [format(\"rgba8\")] RWTexture2D<float4> traced_image;
[numthreads(8, 8, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {
    float2 across = (float2(invocation.xy) + 0.5) / 64.0 * 2.0 - 1.0;
    RayDesc ray;
    ray.Origin = float3(across.x, across.y, 1.0);
    ray.TMin = 0.001;
    ray.Direction = float3(0.0, 0.0, -1.0);
    ray.TMax = 100.0;
    RayQuery<RAY_FLAG_FORCE_OPAQUE | RAY_FLAG_ACCEPT_FIRST_HIT_AND_END_SEARCH> query;
    query.TraceRayInline(scene_geometry, RAY_FLAG_NONE, 0xff, ray);
    query.Proceed();
    bool hit = query.CommittedStatus() == COMMITTED_TRIANGLE_HIT;
    traced_image[invocation.xy] = float4(float3(hit ? 1.0 : 0.0), 1.0);
}
";

const TRACED_SURFACE_ID: &str = "traced-inline";
const HIT_RGBA: [u8; 4] = [255, 255, 255, 255];
const MISSED_RGBA: [u8; 4] = [0, 0, 0, 255];

/// A scene whose one square covers the left half of the picture, the kernel
/// tracing it, and the image it paints.
struct SceneTracedInline {
    sandbox: GpuContextLimitedAccess,
    kernel_id: String,
    bottom_level_id: String,
    top_level_id: String,
    traced: Vec<crate::core::context::PooledTextureHandle>,
}

/// `None` on a device that serves no ray queries, whose refusal of the kernel
/// is checked to say so.
fn a_scene_traced_inline_if_served() -> Option<SceneTracedInline> {
    let sandbox = make_gpu_sandbox_if_available()?;
    let vulkan_device = std::sync::Arc::clone(&sandbox.host_inner().device().inner);
    if !vulkan_device.shader_capability_support().ray_queries {
        let refusal = refusal_message(handle_register_compute_kernel(
            &sandbox,
            &EscalateHandleRegistry::default(),
            "reg-inline".to_string(),
            register_from_slang(TRACE_ONE_INLINE_RAY_PER_PIXEL_SLANG, "compute"),
        ));
        assert!(refusal.contains("RayQueryKHR"), "got: {refusal}");
        return None;
    }
    let kernel_id = register_slang_kernel(&sandbox, TRACE_ONE_INLINE_RAY_PER_PIXEL_SLANG);
    let traced = seeded_chain_textures(&sandbox, [TRACED_SURFACE_ID]);
    let (bottom_level_id, top_level_id) = sandbox
        .escalate(|full| {
            let context = full.host_inner();
            let left_half = context.build_triangles_blas(
                "left half",
                &[
                    -1.0, -1.0, 0.0, 0.0, -1.0, 0.0, 0.0, 1.0, 0.0, -1.0, 1.0, 0.0,
                ],
                &[0, 1, 2, 0, 2, 3],
            )?;
            let scene =
                context.build_tlas("scene", &[TlasInstanceDesc::identity(left_half.clone())])?;
            Ok((
                context.register_acceleration_structure(left_half),
                context.register_acceleration_structure(scene),
            ))
        })
        .expect("a device serving ray queries builds acceleration structures");
    Some(SceneTracedInline {
        sandbox,
        kernel_id,
        bottom_level_id,
        top_level_id,
        traced,
    })
}

impl SceneTracedInline {
    fn trace_through(
        &self,
        acceleration_structure_id: &str,
        kind: EscalateComputeBindingKind,
    ) -> EscalateResponse {
        run_one_dispatch(
            &self.sandbox,
            "trace-inline".to_string(),
            OneDispatchUnderTest {
                bindings: supplied(&[
                    ("scene_geometry", kind, acceleration_structure_id),
                    (
                        "traced_image",
                        EscalateComputeBindingKind::StorageImage,
                        TRACED_SURFACE_ID,
                    ),
                ]),
                group_count_x: 8,
                group_count_y: 8,
                group_count_z: 1,
                kernel_id: self.kernel_id.clone(),
                push_constants_hex: String::new(),
                request_id: "trace-inline".to_string(),
            },
        )
    }
}

/// Each pixel says whether its own ray hit, so a structure that never reached
/// the descriptor, or an image never written, fails on the pixels.
#[test]
fn a_dispatch_traces_rays_through_the_structure_it_binds_by_name() {
    let Some(scene) = a_scene_traced_inline_if_served() else {
        println!("a dispatch tracing rays: no ray queries here — skipping");
        return;
    };
    let answered = scene.trace_through(
        &scene.top_level_id,
        EscalateComputeBindingKind::AccelerationStructure,
    );
    assert!(
        matches!(answered, EscalateResponse::Ok(_)),
        "the dispatch failed: {answered:?}"
    );
    let pixels = read_back_rgba8(
        &scene.sandbox,
        TRACED_SURFACE_ID,
        scene.traced[0].texture(),
        "traced-inline-readback",
    );
    for (index, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
        let expected = if index % 64 < 32 {
            HIT_RGBA
        } else {
            MISSED_RGBA
        };
        assert_eq!(*pixel, expected, "pixel {}, {}", index % 64, index / 64);
    }
}

#[test]
fn only_a_registered_top_level_structure_is_traced_through() {
    let Some(scene) = a_scene_traced_inline_if_served() else {
        println!("structures a dispatch refuses: no ray queries here — skipping");
        return;
    };
    let structure = EscalateComputeBindingKind::AccelerationStructure;
    let bottom_level = refusal_message(scene.trace_through(&scene.bottom_level_id, structure));
    assert!(
        bottom_level.contains("`scene_geometry`") && bottom_level.contains("bottom-level"),
        "got: {bottom_level}"
    );
    let unregistered = refusal_message(scene.trace_through("no-such-structure", structure));
    assert!(
        unregistered.contains("no acceleration structure registered"),
        "got: {unregistered}"
    );
    let another_kind = refusal_message(scene.trace_through(
        &scene.top_level_id,
        EscalateComputeBindingKind::StorageBuffer,
    ));
    assert!(
        another_kind.contains("AccelerationStructure"),
        "got: {another_kind}"
    );
}
