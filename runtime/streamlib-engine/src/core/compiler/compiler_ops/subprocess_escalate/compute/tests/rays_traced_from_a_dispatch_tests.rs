// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Dispatches whose shader traces rays inline through a top-level acceleration
//! structure, and the structures such a binding refuses.

use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::graphics::geometry_buffer_the_helper_holds;
use crate::core::compiler::compiler_ops::subprocess_escalate::{
    WhatAHelperPlacedNodeReaches, handle_escalate_op,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateRequest;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateGeometryBufferUsage, EscalateRequestBuildSceneOfTriangleMeshes,
    EscalateRequestCreateGeometryBuffer, EscalateRequestPlaceTheMeshesOfAScene,
};
use crate::vulkan::rhi::{
    KernelOverASharedPipeline, PassesToCount, RhiCommandRecorder, TlasInstanceDesc,
    VulkanComputeKernel, WhatAPassWasGiven,
};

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

pub(super) const TRACED_SURFACE_ID: &str = "traced-inline";
const HIT_RGBA: [u8; 4] = [255, 255, 255, 255];
const MISSED_RGBA: [u8; 4] = [0, 0, 0, 255];

/// A scene whose one square covers the left half of the picture, the kernel
/// tracing it, and the image it paints.
pub(super) struct SceneTracedInline {
    pub(super) sandbox: GpuContextLimitedAccess,
    pub(super) kernel_id: String,
    bottom_level_id: String,
    top_level_id: String,
    traced: Vec<crate::core::context::PooledTextureHandle>,
}

/// `None` on a device that serves no ray queries, whose refusal of the kernel
/// is checked to say so.
pub(super) fn a_scene_traced_inline_if_served() -> Option<SceneTracedInline> {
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

/// Traces three rays for each pixel of the picture's left half and none for the rest.
fn three_rays_for_each_pixel_on_the_left() -> String {
    let once =
        "query.TraceRayInline(scene_geometry, RAY_FLAG_NONE, 0xff, ray);\n    query.Proceed();";
    let three_times = format!("for (uint n = 0; n < 3 && invocation.x < 32; n++) {{ {once} }}");
    TRACE_ONE_INLINE_RAY_PER_PIXEL_SLANG
        .replace(once, &three_times)
        .replace("bool hit = ", "bool hit = invocation.x < 32 && ")
}

/// Fail-without-fix: count how often the shader ran, add up the passes of a recording, or start a
/// recording from what the one before it counted, and one of these numbers is wrong.
#[test]
fn a_pass_counts_the_rays_its_shader_traced_in_the_recordings_that_ask() {
    let Some(scene) = a_scene_traced_inline_if_served() else {
        println!("a pass counting its rays: no ray queries here — skipping");
        return;
    };
    let context = scene.sandbox.host_inner();
    let vulkan_device = &context.device().inner;
    if !vulkan_device.counts_the_work_of_passes() {
        println!("a pass counting its rays: this card does not count — skipping");
        return;
    }
    let one_for_each = context.compute_kernel_by_id(&scene.kernel_id).unwrap();
    let three_on_the_left = context
        .compute_kernel_by_id(&register_slang_kernel(
            &scene.sandbox,
            &three_rays_for_each_pixel_on_the_left(),
        ))
        .unwrap();
    let the_other_half = context
        .compute_kernel_by_id(&register_slang_kernel(
            &scene.sandbox,
            &TRACE_ONE_INLINE_RAY_PER_PIXEL_SLANG
                .replace("== COMMITTED_TRIANGLE_HIT", "!= COMMITTED_TRIANGLE_HIT"),
        ))
        .unwrap();
    let structure = context
        .acceleration_structure_by_id(&scene.top_level_id)
        .unwrap();
    // Leaves the picture in the layout a dispatch writes it in.
    scene.trace_through(
        &scene.top_level_id,
        EscalateComputeBindingKind::AccelerationStructure,
    );
    let mut recorder = RhiCommandRecorder::new(vulkan_device, "counting rays").unwrap();
    let mut rays_of = |counts: bool, passes: &[(&VulkanComputeKernel, [u32; 2])]| {
        recorder
            .host_inner_mut()
            .count_the_work_of_each_pass(counts.then_some(PassesToCount {
                passes: passes.len() as u32,
                parts: passes.len(),
                adds_up_what_shaders_tell: false,
            }))
            .unwrap();
        recorder.begin().unwrap();
        for (kernel, [across, down]) in passes {
            let mut dispatch = kernel.begin_dispatch();
            dispatch.set_acceleration_structure(0, &structure).unwrap();
            dispatch
                .set_storage_image(1, scene.traced[0].texture())
                .unwrap();
            let counted =
                recorder
                    .host_inner_mut()
                    .begin_counting_a_pass(|| WhatAPassWasGiven::Computes {
                        workgroups: 1,
                        traces_through: None,
                    });
            recorder
                .record_staged_dispatch(dispatch, 0, *across, *down, 1)
                .unwrap();
            recorder.host_inner_mut().end_counting_a_pass(counted);
        }
        recorder.submit_and_wait().unwrap();
        let works = recorder
            .host_inner_mut()
            .work_of_each_pass_of_the_latest_submission();
        works
            .iter()
            .map(|work| work.rays_traced)
            .collect::<Vec<_>>()
    };

    // Painted otherwise first, a picture a counting shader leaves alone shows.
    let left_half_painted: Vec<_> = (0..64).map(|column| column < 32).collect();
    for counting in [&*one_for_each, &*three_on_the_left] {
        rays_of(false, &[(&*the_other_half, [8, 8])]);
        assert_ne!(columns_painted(&scene), left_half_painted);
        rays_of(true, &[(counting, [8, 8])]);
        assert_eq!(columns_painted(&scene), left_half_painted);
    }

    let whole = [(&*one_for_each, [8, 8]), (&*three_on_the_left, [8, 8])];
    assert_eq!(rays_of(true, &whole), [Some(64 * 64), Some(32 * 64 * 3)]);
    assert_eq!(rays_of(false, &whole), []);
    assert_eq!(rays_of(true, &[(&*one_for_each, [2, 1])]), [Some(128)]);
    assert_eq!(rays_of(true, &whole), [Some(64 * 64), Some(32 * 64 * 3)]);
    // More passes than there was room for, of kernels sharing one pipeline.
    let sharing: Vec<_> = (0..70)
        .map(|_| {
            one_for_each
                .sharing_the_pipeline_with_a_descriptor_ring_of_its_own()
                .unwrap()
        })
        .collect();
    let many: Vec<_> = (1..)
        .zip(&sharing)
        .map(|(place, kernel)| (kernel, [place % 8 + 1, 1]))
        .collect();
    let expected: Vec<_> = many
        .iter()
        .map(|(_, [across, _])| Some(64 * u64::from(*across)))
        .collect();
    assert_eq!(rays_of(true, &many), expected);
}

#[test]
fn a_kernel_binding_an_array_of_scenes_is_refused() {
    let Some(scene) = a_scene_traced_inline_if_served() else {
        println!("a kernel binding two scenes: no ray queries here — skipping");
        return;
    };
    let refusal = refusal_message(handle_register_compute_kernel(
        &scene.sandbox,
        &EscalateHandleRegistry::default(),
        "reg-two-scenes".to_string(),
        register_from_slang(
            &TRACE_ONE_INLINE_RAY_PER_PIXEL_SLANG
                .replace("scene_geometry;", "scene_geometry[2];")
                .replace("(scene_geometry,", "(scene_geometry[1],"),
            "compute",
        ),
    ));
    assert!(refusal.contains("is an array of 2"), "got: {refusal}");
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

/// The square is flat, so no point lies in its box and every line through it meets it.
#[test]
fn a_structure_of_structures_says_what_a_ray_through_it_is_tested_against() {
    let Some(scene) = a_scene_traced_inline_if_served() else {
        println!("a structure of structures: no ray queries here — skipping");
        return;
    };
    let context = scene.sandbox.host_inner();
    let structure = |id| context.acceleration_structure_by_id(id).unwrap();
    let [square, whole] = [&scene.bottom_level_id, &scene.top_level_id]
        .map(|id| structure(id).host_inner().as_traced_through());
    assert_eq!([whole.triangles, whole.placed], [2, 1]);
    assert!(square.bytes > 0 && whole.bytes > square.bytes);
    assert_eq!(whole.overlap.around_a_thousand_points, None);
    assert_eq!(whole.overlap.met_by_a_thousand_rays, Some(1000));
}

/// Two meshes in one vertex buffer of 16-byte corners, each with its position 4
/// bytes in: a square over the left half of the picture, then one triangle no
/// ray of it reaches.
pub(super) fn corners_of_a_square_and_of_a_triangle_out_of_view() -> Vec<u8> {
    let square = [
        [-1.0, -1.0],
        [0.0, -1.0],
        [0.0, 1.0],
        [-1.0, -1.0],
        [0.0, 1.0],
        [-1.0, 1.0],
    ];
    let out_of_view = [[9.0, 9.0], [10.0, 9.0], [9.0, 10.0]];
    square
        .iter()
        .chain(&out_of_view)
        .flat_map(|&[x, y]| [f32::NAN, x, y, 0.0])
        .flat_map(f32::to_le_bytes)
        .collect()
}

pub(super) fn lowercase_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Mesh `mesh` moved `x` across, as the wire carries it.
pub(super) fn placed_across(x: f32, mesh: u32, mask: u32) -> String {
    placed_scaled_across(1.0, x, mesh, mask)
}

/// Mesh `mesh` scaled by `scale` along its height and moved `x` across.
fn placed_scaled_across(scale: f32, x: f32, mesh: u32, mask: u32) -> String {
    let transform = [1.0, 0.0, 0.0, x, 0.0, scale, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
    let words = transform
        .iter()
        .map(|value: &f32| value.to_bits())
        .chain([mesh, mask]);
    lowercase_hex(&words.flat_map(u32::to_le_bytes).collect::<Vec<u8>>())
}

/// Which columns of the picture the rays hit something in, every row alike.
fn columns_hit(scene: &SceneTracedInline, acceleration_structure_id: &str) -> Vec<bool> {
    let traced = scene.trace_through(
        acceleration_structure_id,
        EscalateComputeBindingKind::AccelerationStructure,
    );
    assert!(
        matches!(traced, EscalateResponse::Ok(_)),
        "the dispatch failed: {traced:?}"
    );
    columns_painted(scene)
}

/// Which columns of the picture were painted as hit last, every row alike.
pub(super) fn columns_painted(scene: &SceneTracedInline) -> Vec<bool> {
    let pixels = read_back_rgba8(
        &scene.sandbox,
        TRACED_SURFACE_ID,
        scene.traced[0].texture(),
        "scene-of-meshes-readback",
    );
    let rows: Vec<Vec<bool>> = pixels
        .as_chunks::<4>()
        .0
        .chunks(64)
        .map(|row| row.iter().map(|pixel| *pixel == HIT_RGBA).collect())
        .collect();
    assert!(rows.iter().all(|row| *row == rows[0]), "the rows differ");
    rows[0].clone()
}

/// The meshes of one vertex buffer are hit where the scene places them, and
/// where it places them again, in the structure the first answer named.
#[test]
fn a_scene_of_a_geometry_buffers_meshes_is_traced_where_its_meshes_are_placed() {
    let Some(scene) = a_scene_traced_inline_if_served() else {
        println!("a scene of meshes: no ray queries here — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::default();
    let contents = corners_of_a_square_and_of_a_triangle_out_of_view();
    let answered_by_the_host = |request: EscalateRequest| {
        handle_escalate_op(
            &scene.sandbox,
            &registry,
            &WhatAHelperPlacedNodeReaches::of_a_helper_answered_in_this_process(),
            request,
        )
        .expect("a request that always produces a response")
    };
    let created = answered_by_the_host(EscalateRequest::CreateGeometryBuffer(
        EscalateRequestCreateGeometryBuffer {
            byte_size: contents.len().to_string(),
            request_id: "create-corners".to_string(),
            usage: vec![EscalateGeometryBufferUsage::AccelerationStructureInput],
        },
    ));
    let EscalateResponse::Ok(created) = created else {
        panic!("a device tracing rays makes what a build reads: {created:?}");
    };
    geometry_buffer_the_helper_holds(&registry, "the test", &created.handle_id)
        .and_then(|corners| corners.copy_in_from_host_bytes_on_the_gpu(0, &contents))
        .expect("the corners land");
    let build = |meshes: [u32; 4], placed_hex: String| {
        answered_by_the_host(EscalateRequest::BuildSceneOfTriangleMeshes(
            EscalateRequestBuildSceneOfTriangleMeshes {
                boxes_hex: String::new(),
                built_again_hex: String::new(),
                label: "scene of meshes".to_string(),
                meshes_hex: lowercase_hex(&meshes.map(u32::to_le_bytes).concat()),
                placed_hex,
                position_offset: 4,
                request_id: "build-scene".to_string(),
                stride: 16,
                surface_id: created.handle_id.clone(),
            },
        ))
    };
    let place =
        |acceleration_structure_id: &str, placed_hex: String, replaced_run: Option<[u32; 2]>| {
            answered_by_the_host(EscalateRequest::PlaceTheMeshesOfAScene(
                EscalateRequestPlaceTheMeshesOfAScene {
                    acceleration_structure_id: acceleration_structure_id.to_string(),
                    placed_hex,
                    replaced_runs_hex: replaced_run
                        .map(|run| lowercase_hex(&run.map(u32::to_le_bytes).concat())),
                    request_id: "place-scene".to_string(),
                },
            ))
        };
    let square_and_triangle = [0, 6, 6, 3];
    let from_to = |from: usize, to: usize| {
        (0..64)
            .map(|column| (from..to).contains(&column))
            .collect::<Vec<bool>>()
    };

    let both = placed_across(0.0, 0, 0xff) + &placed_across(0.0, 1, 0xff);
    let EscalateResponse::Ok(built) = build(square_and_triangle, both) else {
        panic!("the scene was not built");
    };
    assert_eq!(columns_hit(&scene, &built.handle_id), from_to(0, 32));
    for (placed, hit) in [
        (placed_across(0.5, 0, 0xff), from_to(16, 48)),
        (placed_across(0.0, 0, 0), from_to(0, 0)),
        (placed_across(0.0, 0, 0xff), from_to(0, 32)),
        // One flattened is hit by no ray.
        (placed_scaled_across(0.0, 0.0, 0, 0xff), from_to(0, 0)),
        (placed_across(1.0, 0, 0xff), from_to(32, 64)),
    ] {
        let answer = place(&built.handle_id, placed, None);
        assert!(matches!(answer, EscalateResponse::Ok(_)), "got: {answer:?}");
        assert_eq!(columns_hit(&scene, &built.handle_id), hit);
    }
    // Those a placing does not replace stay where they were.
    let two = placed_across(0.0, 0, 0xff).repeat(2);
    let at_the_right = || placed_across(1.0, 0, 0xff);
    for (placed, replaced_run, hit) in [
        (two, None, from_to(0, 32)),
        (at_the_right(), Some([1, 1]), from_to(0, 64)),
        (at_the_right(), Some([0, 1]), from_to(32, 64)),
    ] {
        let answer = place(&built.handle_id, placed, replaced_run);
        assert!(matches!(answer, EscalateResponse::Ok(_)), "got: {answer:?}");
        assert_eq!(columns_hit(&scene, &built.handle_id), hit);
    }

    for (refused, because) in [
        (
            build([0, 6, 6, 6], placed_across(0.0, 0, 0xff)),
            "mesh 1 takes corners 6..12",
        ),
        (
            build([0, 5, 6, 3], placed_across(0.0, 0, 0xff)),
            "three to a triangle",
        ),
        (
            build(square_and_triangle, placed_across(0.0, 2, 0xff)),
            "names mesh 2",
        ),
        (
            place(
                &built.handle_id,
                placed_across(0.0, 0, 0xff).repeat(3),
                None,
            ),
            "holds from 1 to 2",
        ),
        (
            place(&built.handle_id, at_the_right(), Some([2, 1])),
            "1 placing(s) from 2 are to be replaced, and it holds 2",
        ),
        (
            place(&built.handle_id, at_the_right(), Some([0, 2])),
            "1 mesh(es) placed for 2 placing(s)",
        ),
        (
            place(&built.handle_id, placed_across(f32::NAN, 0, 0xff), None),
            "not finite",
        ),
        (
            place(&scene.top_level_id, placed_across(0.0, 0, 0xff), None),
            "was not built as a scene",
        ),
    ] {
        let refusal = refusal_message(refused);
        assert!(refusal.contains(because), "got: {refusal}");
    }
    // Nothing of a refused placing reaches the scene.
    assert_eq!(columns_hit(&scene, &built.handle_id), from_to(32, 64));
}
