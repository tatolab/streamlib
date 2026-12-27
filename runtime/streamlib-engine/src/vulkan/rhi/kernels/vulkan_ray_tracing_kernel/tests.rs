// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::rhi::spirv_module_rewriting_for_tests::{
    move_binding_to_another_descriptor_set_in_spirv_module, rename_binding_in_spirv_module,
    strip_every_debug_name_from_spirv_module,
};
use crate::core::rhi::{
    RayTracingBindingSpec, RayTracingKernelDescriptor, RayTracingPushConstants,
    RayTracingShaderGroup, RayTracingShaderStageFlags, RayTracingStage,
};
#[cfg(any(target_os = "linux", target_os = "windows"))]
use crate::core::rhi::{
    Texture, TextureDescriptor, TextureFormat, TextureReadbackDescriptor, TextureSourceLayout,
    TextureUsages,
};
#[cfg(any(target_os = "linux", target_os = "windows"))]
use crate::host_rhi::HostTextureExt;
use crate::vulkan::rhi::kernels::vulkan_kernel_capability_refusal::VulkanShaderCapabilitySupport;
use crate::vulkan::rhi::{HostVulkanDevice, VulkanAccelerationStructure};
#[cfg(any(target_os = "linux", target_os = "windows"))]
use crate::vulkan::rhi::{HostVulkanTexture, TlasInstanceDesc, VulkanTextureReadback};

/// Smoke check both that a Vulkan device is available AND that it
/// exposes the `VK_KHR_ray_tracing_pipeline` extension chain. Tests
/// that need RT skip cleanly when either is missing — no devices are
/// faked.
fn try_ray_tracing_device() -> Option<Arc<HostVulkanDevice>> {
    let device = match HostVulkanDevice::new() {
        Ok(d) => d,
        Err(_) => {
            println!("Skipping - no Vulkan device available");
            return None;
        }
    };
    if !device.supports_ray_tracing_pipeline() {
        println!("Skipping - device does not expose VK_KHR_ray_tracing_pipeline");
        return None;
    }
    Some(device)
}

fn rt_test_rgen_spv() -> &'static [u8] {
    include_bytes!(concat!(env!("OUT_DIR"), "/raytracing_test.rgen.spv"))
}
fn rt_test_rmiss_spv() -> &'static [u8] {
    include_bytes!(concat!(env!("OUT_DIR"), "/raytracing_test.rmiss.spv"))
}
fn rt_test_rchit_spv() -> &'static [u8] {
    include_bytes!(concat!(env!("OUT_DIR"), "/raytracing_test.rchit.spv"))
}

fn make_test_kernel(device: &Arc<HostVulkanDevice>, label: &str) -> Result<VulkanRayTracingKernel> {
    let stages = [
        RayTracingStage::ray_gen(rt_test_rgen_spv()),
        RayTracingStage::miss(rt_test_rmiss_spv()),
        RayTracingStage::closest_hit(rt_test_rchit_spv()),
    ];
    let groups = [
        RayTracingShaderGroup::General { general: 0 },
        RayTracingShaderGroup::General { general: 1 },
        RayTracingShaderGroup::TrianglesHit {
            closest_hit: Some(2),
            any_hit: None,
        },
    ];
    let bindings = [
        RayTracingBindingSpec::acceleration_structure(0, RayTracingShaderStageFlags::RAYGEN),
        RayTracingBindingSpec::storage_image(1, RayTracingShaderStageFlags::RAYGEN),
    ];
    VulkanRayTracingKernel::new(
        device,
        &RayTracingKernelDescriptor {
            label,
            stages: &stages,
            groups: &groups,
            bindings: &bindings,
            push_constants: RayTracingPushConstants::NONE,
            max_recursion_depth: 1,
        },
    )
}

fn binding_validation_descriptor<'a>(
    stages: &'a [RayTracingStage<'a>],
    groups: &'a [RayTracingShaderGroup],
    bindings: &'a [RayTracingBindingSpec],
) -> RayTracingKernelDescriptor<'a> {
    RayTracingKernelDescriptor {
        label: "rt-binding-validation",
        stages,
        groups,
        bindings,
        push_constants: RayTracingPushConstants::NONE,
        max_recursion_depth: 1,
    }
}

#[test]
fn rejects_one_slot_the_two_stages_spell_differently() {
    // The miss and closest-hit shaders declare no binding, so the second
    // spelling of slot 0 has to come from a rewrite of the ray-gen blob.
    let respelled = rename_binding_in_spirv_module(rt_test_rgen_spv(), "topLevelAS", "sceneTlas");
    let stages = [
        RayTracingStage::ray_gen(rt_test_rgen_spv()),
        RayTracingStage::miss(&respelled),
    ];
    let groups = [RayTracingShaderGroup::General { general: 0 }];
    let bindings = [
        RayTracingBindingSpec::acceleration_structure(0, RayTracingShaderStageFlags::RAYGEN),
        RayTracingBindingSpec::storage_image(1, RayTracingShaderStageFlags::RAYGEN),
    ];
    let err = validate_bindings_against_spirv(
        &binding_validation_descriptor(&stages, &groups, &bindings),
        &VulkanShaderCapabilitySupport::serving_every_capability_in_every_stage(),
    )
    .expect_err("one slot cannot carry two names");
    let msg = format!("{err}");
    assert!(
        msg.contains("binding 0 is named `topLevelAS`")
            && msg.contains("`sceneTlas`")
            && msg.contains("one slot spelled two ways"),
        "expected both spellings of slot 0, got: {msg}"
    );
}

#[test]
fn a_stage_whose_only_set_is_not_set_0_is_refused_at_validation() {
    let moved_to_set_1 =
        move_binding_to_another_descriptor_set_in_spirv_module(rt_test_rgen_spv(), 0, 1);
    let stages = [RayTracingStage::ray_gen(&moved_to_set_1)];
    let groups = [RayTracingShaderGroup::General { general: 0 }];
    let bindings = [
        RayTracingBindingSpec::acceleration_structure(0, RayTracingShaderStageFlags::RAYGEN),
        RayTracingBindingSpec::storage_image(1, RayTracingShaderStageFlags::RAYGEN),
    ];
    let refusal = validate_bindings_against_spirv(
        &binding_validation_descriptor(&stages, &groups, &bindings),
        &VulkanShaderCapabilitySupport::serving_every_capability_in_every_stage(),
    )
    .expect_err("a binding outside set 0 cannot be bound, so it cannot be dropped in silence");
    let message = format!("{refusal}");
    assert!(
        message.contains("only descriptor set 0 is supported") && message.contains('1'),
        "the refusal must name the unsupported set: {message}"
    );
}

#[test]
fn rejects_a_name_stripped_stage() {
    let stripped = strip_every_debug_name_from_spirv_module(rt_test_rgen_spv());
    let stages = [RayTracingStage::ray_gen(&stripped)];
    let groups = [RayTracingShaderGroup::General { general: 0 }];
    let bindings = [
        RayTracingBindingSpec::acceleration_structure(0, RayTracingShaderStageFlags::RAYGEN),
        RayTracingBindingSpec::storage_image(1, RayTracingShaderStageFlags::RAYGEN),
    ];
    let err = validate_bindings_against_spirv(
        &binding_validation_descriptor(&stages, &groups, &bindings),
        &VulkanShaderCapabilitySupport::serving_every_capability_in_every_stage(),
    )
    .expect_err("a name-stripped blob cannot be bound by name");
    let msg = format!("{err}");
    assert!(
        msg.contains("carries no name") && msg.contains("Slang source"),
        "the refusal must name the cause and the fix, got: {msg}"
    );
}

#[test]
fn rejects_one_name_the_shader_puts_on_two_slots() {
    let collided = rename_binding_in_spirv_module(rt_test_rgen_spv(), "outputImage", "topLevelAS");
    let stages = [RayTracingStage::ray_gen(&collided)];
    let groups = [RayTracingShaderGroup::General { general: 0 }];
    let bindings = [
        RayTracingBindingSpec::acceleration_structure(0, RayTracingShaderStageFlags::RAYGEN),
        RayTracingBindingSpec::storage_image(1, RayTracingShaderStageFlags::RAYGEN),
    ];
    let err = validate_bindings_against_spirv(
        &binding_validation_descriptor(&stages, &groups, &bindings),
        &VulkanShaderCapabilitySupport::serving_every_capability_in_every_stage(),
    )
    .expect_err("one name cannot identify two slots");
    let msg = format!("{err}");
    assert!(
        msg.contains("bindings 0 and 1 are both named `topLevelAS`")
            && msg.contains("one name on two slots"),
        "expected both slots and the name, got: {msg}"
    );
}

#[test]
fn rejects_a_declared_name_the_shader_spells_differently() {
    let stages = [RayTracingStage::ray_gen(rt_test_rgen_spv())];
    let groups = [RayTracingShaderGroup::General { general: 0 }];
    let bindings = [
        RayTracingBindingSpec::acceleration_structure(0, RayTracingShaderStageFlags::RAYGEN)
            .with_name("sceneTlas"),
        RayTracingBindingSpec::storage_image(1, RayTracingShaderStageFlags::RAYGEN),
    ];
    let err = validate_bindings_against_spirv(
        &binding_validation_descriptor(&stages, &groups, &bindings),
        &VulkanShaderCapabilitySupport::serving_every_capability_in_every_stage(),
    )
    .expect_err("a declared name the shader does not use must be refused");
    let msg = format!("{err}");
    assert!(
        msg.contains("declared name `sceneTlas`") && msg.contains("SPIR-V names it `topLevelAS`"),
        "expected both the declared and the reflected name, got: {msg}"
    );
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn kernel_constructs_against_real_device() {
    let Some(device) = try_ray_tracing_device() else {
        return;
    };
    let _kernel = make_test_kernel(&device, "rt-construct").expect("kernel creation");
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn kernel_rejects_missing_binding_in_descriptor() {
    let Some(device) = try_ray_tracing_device() else {
        return;
    };
    // Shader binds 0=AS + 1=storage image; omit binding 1.
    let stages = [
        RayTracingStage::ray_gen(rt_test_rgen_spv()),
        RayTracingStage::miss(rt_test_rmiss_spv()),
        RayTracingStage::closest_hit(rt_test_rchit_spv()),
    ];
    let groups = [
        RayTracingShaderGroup::General { general: 0 },
        RayTracingShaderGroup::General { general: 1 },
        RayTracingShaderGroup::TrianglesHit {
            closest_hit: Some(2),
            any_hit: None,
        },
    ];
    let bindings = [RayTracingBindingSpec::acceleration_structure(
        0,
        RayTracingShaderStageFlags::RAYGEN,
    )];
    let result = VulkanRayTracingKernel::new(
        &device,
        &RayTracingKernelDescriptor {
            label: "rt-missing-binding",
            stages: &stages,
            groups: &groups,
            bindings: &bindings,
            push_constants: RayTracingPushConstants::NONE,
            max_recursion_depth: 1,
        },
    );
    let err = result.expect_err("expected validation failure");
    assert!(
        format!("{err}").contains("binding 1"),
        "expected error about missing binding 1, got: {err}"
    );
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn kernel_rejects_kind_mismatch() {
    let Some(device) = try_ray_tracing_device() else {
        return;
    };
    let stages = [
        RayTracingStage::ray_gen(rt_test_rgen_spv()),
        RayTracingStage::miss(rt_test_rmiss_spv()),
        RayTracingStage::closest_hit(rt_test_rchit_spv()),
    ];
    let groups = [
        RayTracingShaderGroup::General { general: 0 },
        RayTracingShaderGroup::General { general: 1 },
        RayTracingShaderGroup::TrianglesHit {
            closest_hit: Some(2),
            any_hit: None,
        },
    ];
    // Declare binding 0 (which the shader has as AS) as a storage buffer.
    let bindings = [
        RayTracingBindingSpec::storage_buffer(0, RayTracingShaderStageFlags::RAYGEN),
        RayTracingBindingSpec::storage_image(1, RayTracingShaderStageFlags::RAYGEN),
    ];
    let result = VulkanRayTracingKernel::new(
        &device,
        &RayTracingKernelDescriptor {
            label: "rt-kind-mismatch",
            stages: &stages,
            groups: &groups,
            bindings: &bindings,
            push_constants: RayTracingPushConstants::NONE,
            max_recursion_depth: 1,
        },
    );
    let err = result.expect_err("expected validation failure");
    let msg = format!("{err}");
    assert!(
        msg.contains("binding 0") && msg.contains("StorageBuffer"),
        "expected mismatch error mentioning binding 0 + StorageBuffer, got: {msg}"
    );
}

/// An index past the last vertex must be refused before the build, not
/// handed to the driver: the AS build reads `vertexData` through a buffer
/// device address that no robustness guarantee bounds, so a device that
/// accepts it reads out of bounds and reports nothing.
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_blas_build_refuses_an_index_past_the_last_vertex() {
    let Some(device) = try_ray_tracing_device() else {
        return;
    };
    let vertices: [f32; 9] = [
        -0.6, -0.6, 0.5, //
        0.6, -0.6, 0.5, //
        0.0, 0.6, 0.5, //
    ];
    let refusal = VulkanAccelerationStructure::build_triangles_blas(
        &device,
        "rt-test-blas-out-of-range-index",
        &vertices,
        &[0, 1, 3],
    )
    .expect_err("index 3 over three vertices cannot be built in silence");
    let message = refusal.to_string();
    assert!(
        message.contains("index 3") && message.contains("outside the 3 supplied"),
        "the refusal must name the index and the vertex count: {message}"
    );
}

/// Build a 1-triangle BLAS, single-instance TLAS, and run trace-rays
/// against a 64×64 storage image. Reads the result back and checks
/// that the center pixel is hit (barycentric color, mostly red) and
/// the corner pixels are miss (dark blue from rmiss).
#[cfg(any(target_os = "linux", target_os = "windows"))]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn trace_rays_produces_hit_and_miss_pixels() {
    let Some(device) = try_ray_tracing_device() else {
        return;
    };

    // Triangle in clip-space-ish coords: covers the center of the
    // [-1,1]² launch window, leaves the corners uncovered.
    let vertices: [f32; 9] = [
        -0.6, -0.6, 0.5, //
        0.6, -0.6, 0.5, //
        0.0, 0.6, 0.5, //
    ];
    let indices: [u32; 3] = [0, 1, 2];
    let blas = VulkanAccelerationStructure::build_triangles_blas(
        &device,
        "rt-test-blas",
        &vertices,
        &indices,
    )
    .expect("BLAS build");
    assert_eq!(
        blas.kind(),
        crate::vulkan::rhi::AccelerationStructureKind::BottomLevel
    );
    assert!(
        blas.device_address() != 0,
        "BLAS device_address must be non-zero — got {:#x}",
        blas.device_address()
    );

    let instance = TlasInstanceDesc::identity(blas.clone());
    let tlas = VulkanAccelerationStructure::build_tlas(
        &device,
        "rt-test-tlas",
        std::slice::from_ref(&instance),
    )
    .expect("TLAS build");
    assert!(
        tlas.device_address() != 0,
        "TLAS device_address must be non-zero"
    );

    // Storage image (64×64 RGBA8) + bring it into GENERAL before the kernel binds.
    const W: u32 = 64;
    const H: u32 = 64;
    let texture = HostVulkanTexture::new_device_local(
        &device,
        &TextureDescriptor {
            label: Some("rt-test-output"),
            width: W,
            height: H,
            format: TextureFormat::Rgba8Unorm,
            usage: TextureUsages::STORAGE_BINDING | TextureUsages::COPY_SRC,
            mip_level_count: 1,
            shape: crate::core::rhi::TextureShape::Flat,
        },
    )
    .expect("texture creation");
    let stream_texture = Texture::from_vulkan(texture);
    let image = stream_texture.vulkan_inner().image().expect("image handle");
    HostVulkanTexture::transition_to_general(&device, image).expect("transition output to GENERAL");

    let kernel = make_test_kernel(&device, "rt-trace-test").expect("kernel creation");
    kernel
        .set_acceleration_structure(0, &tlas)
        .expect("set TLAS");
    kernel
        .set_storage_image(1, &stream_texture)
        .expect("set storage image");
    kernel.trace_rays(W, H, 1).expect("trace_rays");

    let readback = VulkanTextureReadback::new_into_project_error(
        &device,
        &TextureReadbackDescriptor {
            label: "rt-test-readback",
            format: TextureFormat::Rgba8Unorm,
            width: W,
            height: H,
        },
    )
    .expect("readback construction");
    let ticket = readback
        .submit(&stream_texture, TextureSourceLayout::General)
        .expect("readback submit");
    let bytes = readback
        .wait_and_read(ticket, u64::MAX)
        .expect("readback wait_and_read");

    // Center pixel — closest-hit shader writes barycentric color.
    // Triangle vertices arranged so the center ray hits at barycentric
    // ≈ (0, 1/3, 2/3), which the rchit shader stores as
    // (red=0, green~85, blue~170) in RGBA8. The miss shader writes
    // a dark blue (13, 13, 51) — green is the discriminator: above
    // 50 means we hit, below 30 means we missed. The test was
    // originally too lenient (`any channel > 0`) — that passed even
    // when *every* ray missed (sky color is non-zero), so the test
    // didn't lock in the AS-actually-being-hit invariant.
    let center_idx = ((H / 2) * W + (W / 2)) as usize * 4;
    let center_g = bytes[center_idx + 1];
    assert!(
        center_g > 50,
        "center pixel should be lit by closest-hit shader (green > 50 from barycentric blend), got rgb=({}, {}, {}). Likely the AS isn't being hit — every ray returned the miss-shader color.",
        bytes[center_idx],
        bytes[center_idx + 1],
        bytes[center_idx + 2],
    );

    // Corner pixel — should be miss-shader's dark blue (~ 0.05, 0.05, 0.20).
    let corner = (bytes[0], bytes[1], bytes[2]);
    assert!(
        corner.2 > corner.0 && corner.2 > corner.1 && corner.2 < 100,
        "corner pixel should be dark blue from miss shader (~13,13,51); got rgb=({}, {}, {})",
        corner.0,
        corner.1,
        corner.2
    );
}

/// A ray-tracing kernel with its TLAS, the BLAS the TLAS instances and the
/// image it writes all bound, ready to trace.
#[cfg(any(target_os = "linux", target_os = "windows"))]
struct BoundTraceUnderTest {
    kernel: VulkanRayTracingKernel,
    tlas: VulkanAccelerationStructure,
    blas: VulkanAccelerationStructure,
    #[allow(
        dead_code,
        reason = "held so the image outlives every trace writing it"
    )]
    written: Texture,
}

/// The side of the image a trace under test writes.
#[cfg(any(target_os = "linux", target_os = "windows"))]
const TRACED_SIDE: u32 = 16;

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn bound_trace_under_test(device: &Arc<HostVulkanDevice>, label: &str) -> BoundTraceUnderTest {
    let blas = VulkanAccelerationStructure::build_triangles_blas(
        device,
        "released-blas",
        &[-0.6, -0.6, 0.5, 0.6, -0.6, 0.5, 0.0, 0.6, 0.5],
        &[0, 1, 2],
    )
    .expect("BLAS build");
    let tlas = VulkanAccelerationStructure::build_tlas(
        device,
        "released-tlas",
        &[TlasInstanceDesc::identity(blas.clone())],
    )
    .expect("TLAS build");
    let written = Texture::from_vulkan(
        HostVulkanTexture::new_device_local(
            device,
            &TextureDescriptor {
                label: Some("released-trace-output"),
                width: TRACED_SIDE,
                height: TRACED_SIDE,
                format: TextureFormat::Rgba8Unorm,
                usage: TextureUsages::STORAGE_BINDING,
                mip_level_count: 1,
                shape: crate::core::rhi::TextureShape::Flat,
            },
        )
        .expect("texture creation"),
    );
    let image = written.vulkan_inner().image().expect("image handle");
    HostVulkanTexture::transition_to_general(device, image).expect("transition output to GENERAL");
    let kernel = make_test_kernel(device, label).expect("kernel creation");
    kernel
        .set_acceleration_structure(0, &tlas)
        .expect("set TLAS");
    kernel
        .set_storage_image(1, &written)
        .expect("set storage image");
    BoundTraceUnderTest {
        kernel,
        tlas,
        blas,
        written,
    }
}

/// A ray-tracing kernel and the structures it traced, let go of while another
/// stream's work is held back on the GPU, are destroyed without waiting for
/// that work, and the other stream submits meanwhile without stalling.
#[cfg(any(target_os = "linux", target_os = "windows"))]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_ray_tracing_kernel_and_its_structures_released_while_another_streams_work_runs_wait_for_none_of_it()
 {
    use crate::vulkan::rhi::kernels::a_release_while_gpu_work_is_held_back_test_fixture::release_while_another_streams_work_is_held_back;

    let Some(device) = try_ray_tracing_device() else {
        return;
    };
    let traced = bound_trace_under_test(&device, "released-while-another-stream-runs");
    traced
        .kernel
        .trace_rays(TRACED_SIDE, TRACED_SIDE, 1)
        .expect("the kernel traces");

    release_while_another_streams_work_is_held_back(&device, move || drop(traced))
        .assert_neither_waited_on_the_other("a ray-tracing kernel and its structures");
}

/// A ray-tracing kernel with its bindings traced once, the trace held back on
/// the GPU behind `gate`.
#[cfg(any(target_os = "linux", target_os = "windows"))]
fn a_trace_held_back_behind(
    device: &Arc<HostVulkanDevice>,
    label: &str,
    gate: &crate::vulkan::rhi::HostVulkanTimelineSemaphore,
) -> BoundTraceUnderTest {
    let traced = bound_trace_under_test(device, label);
    traced
        .kernel
        .host_inner()
        .submit_trace_rays(TRACED_SIDE, TRACED_SIDE, 1, Some((gate, 1)), &[])
        .expect("the trace is held back");
    traced
}

/// The structures a trace reads, let go of while that trace is held back on
/// the GPU, are not destroyed until it has run, and are once it has; another
/// stream submits while the release waits without stalling.
#[cfg(any(target_os = "linux", target_os = "windows"))]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn structures_released_while_a_trace_reading_them_is_held_wait_for_that_trace_alone() {
    use crate::vulkan::rhi::HostVulkanTimelineSemaphore;
    use crate::vulkan::rhi::kernels::a_release_while_gpu_work_is_held_back_test_fixture::release_while_its_own_work_is_held_back;

    let Some(device) = try_ray_tracing_device() else {
        return;
    };
    let gate = HostVulkanTimelineSemaphore::new(device.device(), 0).expect("a host timeline");
    let BoundTraceUnderTest {
        kernel,
        tlas,
        blas,
        written,
    } = a_trace_held_back_behind(&device, "structures-released-while-traced", &gate);

    let what_it_did =
        release_while_its_own_work_is_held_back(&device, &gate, move || drop((tlas, blas)));
    drop((kernel, written));
    what_it_did.assert_it_waited_for_its_own_work_alone("a TLAS and the BLAS it instances");
}

/// A ray-tracing kernel let go of while its trace is held back on the GPU is
/// not destroyed until the trace has run, and is once it has; the bindings
/// that kept its structures alive went once the trace was submitted.
#[cfg(any(target_os = "linux", target_os = "windows"))]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_ray_tracing_kernel_released_while_its_trace_is_held_waits_for_that_trace_alone() {
    use crate::vulkan::rhi::HostVulkanTimelineSemaphore;
    use crate::vulkan::rhi::kernels::a_release_while_gpu_work_is_held_back_test_fixture::release_while_its_own_work_is_held_back;

    let Some(device) = try_ray_tracing_device() else {
        return;
    };
    let gate = HostVulkanTimelineSemaphore::new(device.device(), 0).expect("a host timeline");
    let BoundTraceUnderTest {
        kernel,
        tlas,
        blas,
        written,
    } = a_trace_held_back_behind(&device, "kernel-released-while-traced", &gate);

    let what_it_did = release_while_its_own_work_is_held_back(&device, &gate, move || drop(kernel));
    drop((tlas, blas, written));
    what_it_did.assert_it_waited_for_its_own_work_alone("a ray-tracing kernel");
}

/// The shortened bound on a destruction's wait, in the tests of what a leak
/// keeps.
#[cfg(any(target_os = "linux", target_os = "windows"))]
const A_DESTRUCTION_WAITS_AT_MOST: std::time::Duration = std::time::Duration::from_millis(250);

/// How far below two shortened waits a release that waited once ends: a
/// second wait on the same trace would take it past both.
#[cfg(any(target_os = "linux", target_os = "windows"))]
const SHORT_OF_A_SECOND_WAIT_BY: std::time::Duration = std::time::Duration::from_millis(50);

/// Assert letting go past a held trace leaked one resource, `leaked`, within
/// one shortened wait, `release_took`, naming `why_a_second_would_run`.
#[cfg(any(target_os = "linux", target_os = "windows"))]
fn assert_leaked_once_within_one_wait(
    leaked: usize,
    release_took: std::time::Duration,
    why_a_second_would_run: &str,
) {
    assert_eq!(
        leaked, 1,
        "{why_a_second_would_run}: {leaked} leaked in {release_took:?}"
    );
    assert!(
        release_took < 2 * A_DESTRUCTION_WAITS_AT_MOST - SHORT_OF_A_SECOND_WAIT_BY,
        "{why_a_second_would_run}: the release took {release_took:?}"
    );
}

/// How many were leaked, and how long it took, when `release` let go of part
/// of a bound trace under test, while a trace reading it all outlasts
/// [`A_DESTRUCTION_WAITS_AT_MOST`]. The rest is let go of once the trace ran.
#[cfg(any(target_os = "linux", target_os = "windows"))]
fn leaked_letting_go_past_a_held_trace(
    device: &Arc<HostVulkanDevice>,
    label: &str,
    release: impl FnOnce(
        &mut Option<VulkanRayTracingKernel>,
        &mut Option<VulkanAccelerationStructure>,
        &mut Option<VulkanAccelerationStructure>,
    ),
) -> (usize, std::time::Duration) {
    use crate::vulkan::rhi::HostVulkanTimelineSemaphore;
    use crate::vulkan::rhi::gpu_let_go_on_drop_test_fixture::GpuLetGoOnDrop;

    let gate = HostVulkanTimelineSemaphore::new(device.device(), 0).expect("a host timeline");
    let held_back_trace = GpuLetGoOnDrop::holding_back(device, &gate);
    let BoundTraceUnderTest {
        kernel,
        tlas,
        blas,
        written,
    } = a_trace_held_back_behind(device, label, &gate);
    let (mut kernel, mut tlas, mut blas) = (Some(kernel), Some(tlas), Some(blas));
    let destroyed = &device.resources_destroyed_once_their_submissions_complete;
    let leaked_before = destroyed.leaked_count();

    let released_since = std::time::Instant::now();
    {
        let _bound = destroyed.wait_at_most(A_DESTRUCTION_WAITS_AT_MOST);
        release(&mut kernel, &mut tlas, &mut blas);
    }
    let release_took = released_since.elapsed();
    let leaked = destroyed.leaked_count() - leaked_before;
    held_back_trace.let_go();
    held_back_trace.drain();
    drop((kernel, tlas, blas, written));
    (leaked, release_took)
}

/// A TLAS and the BLAS it instances, let go of while a trace reading them
/// outlasts a shortened wait, are leaked within that one wait: the TLAS is
/// counted, and what it leaks keeps the BLAS, so the BLAS never waits on the
/// same trace again.
#[cfg(any(target_os = "linux", target_os = "windows"))]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_tlas_leaked_past_a_held_trace_keeps_the_blas_it_instances_within_one_wait() {
    let Some(device) = try_ray_tracing_device() else {
        return;
    };
    let (leaked, release_took) =
        leaked_letting_go_past_a_held_trace(&device, "tlas-leaked", |_, tlas, blas| {
            drop((tlas.take(), blas.take()));
        });
    assert_leaked_once_within_one_wait(
        leaked,
        release_took,
        "a TLAS leaked past its trace did not keep the BLAS it instances, which waited on the \
         same trace again",
    );
}

/// A ray-tracing kernel with a TLAS bound to it again, let go of after that
/// TLAS and its BLAS while a trace reading them all outlasts a shortened wait,
/// is leaked within that one wait: the kernel is counted, and what it leaks
/// keeps the structures bound to it, so they never wait on the same trace.
#[cfg(any(target_os = "linux", target_os = "windows"))]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_ray_tracing_kernel_leaked_past_a_held_trace_keeps_what_it_binds_within_one_wait() {
    let Some(device) = try_ray_tracing_device() else {
        return;
    };
    let (leaked, release_took) =
        leaked_letting_go_past_a_held_trace(&device, "kernel-leaked", |kernel, tlas, blas| {
            kernel
                .as_ref()
                .expect("the kernel")
                .set_acceleration_structure(0, tlas.as_ref().expect("the TLAS"))
                .expect("the TLAS is bound again");
            drop((tlas.take(), blas.take(), kernel.take()));
        });
    assert_leaked_once_within_one_wait(
        leaked,
        release_took,
        "a ray-tracing kernel leaked past its trace did not keep what it binds, which waited on \
         the same trace again",
    );
}

/// A ray-tracing kernel whose trace's submit was refused once its fence was
/// reset is destroyed without waiting for that fence, which no accepted
/// submission signals, and is not leaked.
#[cfg(any(target_os = "linux", target_os = "windows"))]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_ray_tracing_kernel_whose_trace_was_refused_is_destroyed_without_waiting_for_its_fence() {
    let Some(device) = try_ray_tracing_device() else {
        return;
    };
    let BoundTraceUnderTest {
        kernel,
        tlas,
        blas,
        written,
    } = bound_trace_under_test(&device, "trace-refused");
    kernel.host_inner().refuse_the_next_submit();
    let refused = kernel
        .host_inner()
        .submit_trace_rays(TRACED_SIDE, TRACED_SIDE, 1, None, &[]);
    let waited_for_with_nothing_submitted = kernel.host_inner().wait_for_the_trace_submitted();
    let destroyed = &device.resources_destroyed_once_their_submissions_complete;
    let leaked_before = destroyed.leaked_count();

    {
        let _bound = destroyed.wait_at_most(A_DESTRUCTION_WAITS_AT_MOST);
        drop(kernel);
    }
    let leaked = destroyed.leaked_count() - leaked_before;
    drop((tlas, blas, written));

    assert!(
        refused.is_err(),
        "the test's refusal of the submit was not seen"
    );
    assert!(
        waited_for_with_nothing_submitted.is_ok(),
        "waiting for a trace whose submit was refused failed"
    );
    assert_eq!(
        leaked, 0,
        "a ray-tracing kernel whose trace was refused waited for a fence nothing signals, and \
         was leaked"
    );
}
