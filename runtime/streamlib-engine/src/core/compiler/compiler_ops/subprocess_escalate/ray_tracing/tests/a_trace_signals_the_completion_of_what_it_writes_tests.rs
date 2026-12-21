// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A trace writing a storage image whose writes signal a completion timeline
//! signals it in its own submission, as a batch of passes writing the image
//! does, and its reply names the value; a pass list and a trace of one image
//! each wait for the other with nothing but their barriers between them.

use std::sync::Arc;

use super::super::super::gpu_held_back_by_a_test_fixture::a_write_outside_a_pass_list_held_back_on_the_gpu;
use super::*;
use crate::core::context::gpu_context::StorageBufferAllocationFlavor;
use crate::core::context::gpu_context::one_pass_over_a_surface_test_fixture::OnePassOverASurface;
use crate::core::rhi::{
    RayTracingBindingSpec, RayTracingKernelDescriptor, RayTracingPushConstants,
    RayTracingShaderGroup, RayTracingShaderStageFlags, RayTracingStage,
    ShaderCompilationTargetStage, TensorStorageBufferLayout, TextureDescriptor,
};
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

const OUTPUT_KEPT_IN_THIS_PROCESS_SURFACE_ID: &str = "traced-output-kept-in-this-process";
const SIGNALED_OUTPUT_SURFACE_ID: &str = "traced-output-carrying-a-completion-timeline";

/// Writes each value of the buffer its own place, and one.
const WRITE_EVERY_VALUE_RAY_GEN_SLANG: &str = "\
[[vk::binding(0, 0)]] RWStructuredBuffer<uint> values;
void main() {
    uint at = DispatchRaysIndex().x;
    values[at] = at + 1;
}
";

/// Register a storage image `scene` can trace into, whose memory cannot leave
/// the process, under [`OUTPUT_KEPT_IN_THIS_PROCESS_SURFACE_ID`].
fn register_an_output_kept_in_this_process(scene: &ARayTracedSceneUnderTest) {
    let gpu = scene.sandbox.host_inner();
    let output = gpu
        .device()
        .create_texture_local(
            &TextureDescriptor::new(
                TRACED_GRID_WIDTH,
                TRACED_GRID_HEIGHT,
                TextureFormat::Rgba8Unorm,
            )
            .with_usage(TextureUsages::STORAGE_BINDING | TextureUsages::COPY_DST),
        )
        .expect("a storage image");
    gpu.register_texture(OUTPUT_KEPT_IN_THIS_PROCESS_SURFACE_ID, output);
}

/// `scene`'s trace into the image registered by
/// [`register_an_output_kept_in_this_process`].
fn a_trace_into_the_output_kept_in_this_process(
    scene: &ARayTracedSceneUnderTest,
) -> EscalateResponse {
    scene.trace(make_run_req(
        "trace-into-an-output-kept-in-this-process",
        &scene.kernel_id,
        &scene.tlas_id,
        OUTPUT_KEPT_IN_THIS_PROCESS_SURFACE_ID,
    ))
}

/// A trace into a storage image whose writes signal a completion timeline,
/// held back on the GPU behind the barrier ahead of it: the trace records the
/// value it signals on the image's timeline after the barrier's, which the
/// timeline reaches once the GPU is let go; the reply names that value beside
/// the layout the image rests in.
///
/// Fail-without-fix: submit the trace signaling nothing, and the image's
/// latest write is the barrier's, so the reply names no value for it and a
/// reader checking it out waits for the barrier alone.
#[test]
fn a_trace_signals_the_completion_timeline_of_the_storage_image_it_writes() {
    let Some(scene) = make_ray_traced_scene_if_available() else {
        println!("a_trace_signals_the_completion_timeline: no RT device — skipping");
        return;
    };
    let _held_signaled_output = scene
        .sandbox
        .escalate(|full| {
            let output = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(
                    TRACED_GRID_WIDTH,
                    TRACED_GRID_HEIGHT,
                    TextureFormat::Rgba8Unorm,
                )
                .with_usage(TextureUsages::STORAGE_BINDING | TextureUsages::COPY_SRC),
            )?;
            let completion_timeline = Arc::new(HostVulkanTimelineSemaphore::new(
                full.host_vulkan_device_arc()?.device(),
                0,
            )?);
            full.register_texture_with_completion_timeline(
                SIGNALED_OUTPUT_SURFACE_ID,
                output.texture().clone(),
                Some(completion_timeline),
            );
            Ok(output)
        })
        .expect("a storage image whose writes signal a completion timeline");

    let (response, value_signaled) = a_write_outside_a_pass_list_held_back_on_the_gpu(
        scene.sandbox.host_inner(),
        SIGNALED_OUTPUT_SURFACE_ID,
        || {
            scene.trace(make_run_req(
                "trace-held-back",
                &scene.kernel_id,
                &scene.tlas_id,
                SIGNALED_OUTPUT_SURFACE_ID,
            ))
        },
    );
    let EscalateResponse::Ok(ok) = response else {
        panic!("the trace was refused: {response:?}");
    };
    let image_after = ok
        .texture_layouts_after_the_run
        .expect("a trace names the layout each image it binds rests in");
    let signaled_output = image_after
        .iter()
        .find(|after| after.surface_id == SIGNALED_OUTPUT_SURFACE_ID)
        .expect("the trace names its storage image");
    assert_eq!(
        signaled_output.image_layout,
        streamlib_consumer_rhi::VulkanLayout::GENERAL.0
    );
    assert_eq!(
        signaled_output.timeline_value,
        Some(value_signaled.to_string()),
        "the reply names the value the trace signaled"
    );
}

/// A pass list clearing the image a trace writes, submitted before anything
/// waited for the trace: the clear waits for the ray tracing shaders' write.
///
/// Fail-without-fix: note the image as written in the compute stage, and
/// synchronization validation finds the clear's layout transition racing the
/// trace's write.
#[test]
fn a_pass_list_waits_for_a_trace_writing_its_image() {
    let Some(scene) = make_ray_traced_scene_if_available() else {
        println!("a_pass_list_waits_for_a_trace: no RT device — skipping");
        return;
    };
    register_an_output_kept_in_this_process(&scene);
    let clear = OnePassOverASurface::clearing(
        scene.sandbox.host_inner(),
        OUTPUT_KEPT_IN_THIS_PROCESS_SURFACE_ID,
        [0.0; 4],
    );
    // The barrier ahead of the trace, then the trace itself.
    let traced = clear.run_behind_a_write_nothing_waited_for(1, || {
        a_trace_into_the_output_kept_in_this_process(&scene)
    });
    assert!(matches!(traced, EscalateResponse::Ok(_)), "{traced:?}");
}

/// A trace into an image a pass list nothing has waited for clears: the
/// barrier ahead of the trace waits for the clear.
///
/// Fail-without-fix: barrier the image as one nothing has written, and
/// synchronization validation finds the barrier's layout transition racing
/// the clear.
#[test]
fn a_trace_waits_for_a_pass_list_writing_its_image() {
    let Some(scene) = make_ray_traced_scene_if_available() else {
        println!("a_trace_waits_for_a_pass_list: no RT device — skipping");
        return;
    };
    register_an_output_kept_in_this_process(&scene);
    let clear = OnePassOverASurface::clearing(
        scene.sandbox.host_inner(),
        OUTPUT_KEPT_IN_THIS_PROCESS_SURFACE_ID,
        [0.0; 4],
    );
    let traced =
        clear.run_ahead_of_a_write(|| a_trace_into_the_output_kept_in_this_process(&scene));
    assert!(matches!(traced, EscalateResponse::Ok(_)), "{traced:?}");
}

/// A list reading the buffer a trace nothing has waited for wrote reads what
/// the trace wrote: the trace closes behind a barrier over it.
///
/// Fail-without-fix: record no barrier after the trace, and synchronization
/// validation finds the list reading the buffer with the write unfinished.
#[test]
fn a_pass_list_reads_the_buffer_a_trace_wrote() {
    const VALUES: u32 = 32;
    let Some(sandbox) = make_ray_tracing_sandbox_if_available() else {
        println!("a_pass_list_reads_the_buffer_a_trace_wrote: no RT device — skipping");
        return;
    };
    let gpu = sandbox.host_inner();
    let layout =
        TensorStorageBufferLayout::from_wire(vec![VALUES as u64], "int32").expect("a layout");
    let written = gpu
        .acquire_storage_buffer_of_flavor(
            &layout,
            StorageBufferAllocationFlavor::CallerHeldHostVisible,
        )
        .expect("a storage buffer");
    let ray_gen = gpu
        .compile_slang_shader_source_to_spirv(
            WRITE_EVERY_VALUE_RAY_GEN_SLANG,
            ShaderCompilationTargetStage::RayGeneration,
            "main",
            "write-every-value",
        )
        .expect("the test's Slang compiles");
    let kernel = gpu
        .create_ray_tracing_kernel(&RayTracingKernelDescriptor {
            label: "write-every-value",
            stages: &[RayTracingStage::ray_gen(&ray_gen)],
            groups: &[RayTracingShaderGroup::General { general: 0 }],
            bindings: &[RayTracingBindingSpec::storage_buffer(
                0,
                RayTracingShaderStageFlags::RAYGEN,
            )],
            push_constants: RayTracingPushConstants::NONE,
            max_recursion_depth: 1,
        })
        .expect("the writing kernel");
    kernel
        .set_storage_buffer(0, &written)
        .expect("the buffer binds");
    let reading = OnePassOverASurface::reading_the_buffer(gpu, &written, VALUES);
    reading.run_behind(|| {
        kernel
            .host_inner()
            .submit_trace_rays(VALUES, 1, 1, None, &[])
            .expect("the trace is submitted")
    });
    let expected: Vec<u8> = (0..VALUES)
        .flat_map(|at| [(at + 1) as u8, 0, 0, 255])
        .collect();
    assert_eq!(reading.sampled_texels(), expected);
}
