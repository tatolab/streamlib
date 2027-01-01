// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A raster pass reading what an earlier compute pass of its list wrote: a
//! storage image already in the layout the read takes, and a buffer it fetches
//! vertices from.

use std::sync::Arc;

use super::*;
use crate::core::context::TextureAccessLeft;
use crate::core::context::pass_declaration::{
    AccessUsage, ClearValue, ComputePass, DeclaredKernel, KernelInterface, LoadOp, PassDeclaration,
    PassKind, PassStages, RasterDraw, RasterPass, ResourceAccess, StorageAccess, SubresourceRange,
};
use crate::core::context::{BoundKernel, BoundResource, PassListBoundForOneSubmission};
use crate::core::rhi::DrawCall;

/// The side of both textures, in pixels.
const PICTURE_SIDE: u32 = 64;

/// The shade the compute pass writes: exactly 128/255, which every driver
/// stores as 128.
const WRITTEN_SHADE: u8 = 128;

/// Fills the storage image with [`WRITTEN_SHADE`] in every color channel.
const FILL_THE_STORAGE_IMAGE_SLANG: &str = "\
[[vk::binding(0, 0)]] [format(\"rgba8\")] RWTexture2D<float4> filled_image;
[numthreads(8, 8, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {
    float shade = 128.0 / 255.0;
    filled_image[invocation.xy] = float4(shade, shade, shade, 1.0);
}
";

/// Draws each pixel the storage image holds, read through its storage
/// binding.
const DRAW_THE_STORAGE_IMAGE_FRAGMENT_SLANG: &str = "\
[[vk::binding(0, 0)]] [format(\"rgba8\")] readonly RWTexture2D<float4> image_the_compute_pass_wrote;
float4 main(float4 fragment_position : SV_Position) : SV_Target {
    return image_the_compute_pass_wrote[int2(fragment_position.xy)];
}
";

/// A compute pass writes a storage image, leaving it in GENERAL, and a later
/// raster pass of the same list reads it through a storage binding, which
/// takes GENERAL too: the raster pass still barriers the image, so its read
/// lands after the write. The drawn picture holds what the compute pass
/// wrote, and synchronization validation finds no hazard between the two.
///
/// Mental-revert: skipping the barrier of a texture already in its layout
/// that the raster pass does not write leaves nothing ordering the compute
/// write before the fragment read, which synchronization validation reports
/// as a read after write.
#[test]
fn a_raster_pass_reads_a_storage_image_an_earlier_compute_pass_wrote() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a raster pass reads what a compute pass wrote: no GPU — skipping");
        return;
    };
    let validation_counts_before = sandbox
        .host_inner()
        .device()
        .inner
        .validation_layer_message_counts();
    let registry = EscalateHandleRegistry::new();
    let graphics_kernel_id = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang(
            "reg-draw-the-storage-image",
            DRAW_THE_STORAGE_IMAGE_FRAGMENT_SLANG,
        ),
    )
    .handle_id;
    let storage_surface_id = format!("compute-written-{}", uuid::Uuid::new_v4().simple());
    let drawn_surface_id = format!("raster-drawn-{}", uuid::Uuid::new_v4().simple());

    let held = sandbox
        .escalate(|full| {
            let host = full.host_inner();
            let spirv = host.compile_slang_shader_source_to_spirv(
                FILL_THE_STORAGE_IMAGE_SLANG,
                ShaderCompilationTargetStage::Compute,
                "main",
                "fill_the_storage_image",
            )?;
            let (_, compute_kernel) =
                full.create_or_reuse_compute_kernel(&spirv, 0, &[], "main", &[])?;
            let graphics_kernel = full
                .graphics_kernel_by_id(&graphics_kernel_id)
                .expect("the graphics kernel just registered");

            let storage_texture = full.acquire_texture(
                &TexturePoolDescriptor::new(PICTURE_SIDE, PICTURE_SIDE, TextureFormat::Rgba8Unorm)
                    .with_usage(TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING),
            )?;
            let drawn_texture = full.acquire_texture(
                &TexturePoolDescriptor::new(PICTURE_SIDE, PICTURE_SIDE, TextureFormat::Rgba8Unorm)
                    .with_usage(TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC),
            )?;
            for (surface_id, texture) in [
                (&storage_surface_id, &storage_texture),
                (&drawn_surface_id, &drawn_texture),
            ] {
                full.register_texture_left_as(
                    surface_id,
                    texture.texture().clone(),
                    TextureAccessLeft::never_written(),
                );
            }
            let registration_of = |surface_id: &str| {
                full.resolve_texture_registration_by_surface_id(surface_id, None, 0, 0)
            };
            let storage_registration = registration_of(&storage_surface_id)?;
            let drawn_registration = registration_of(&drawn_surface_id)?;

            let mut bound = PassListBoundForOneSubmission::default();
            let storage_image = bound.resource_of_the_surface(
                &storage_surface_id,
                BoundResource::Texture(storage_registration.clone()),
            );
            let drawn_picture = bound.resource_of_the_surface(
                &drawn_surface_id,
                BoundResource::Texture(drawn_registration.clone()),
            );
            let compute_kernel_id = bound.bind_the_kernel(
                "fill the storage image",
                BoundKernel::Compute(Arc::clone(&compute_kernel)),
            );
            let graphics_kernel_id = bound.bind_the_kernel(
                &graphics_kernel_id,
                BoundKernel::Graphics(Arc::clone(&graphics_kernel)),
            );
            let level_0_of_layer_0 = SubresourceRange::level_of_layer(0, 0);
            bound.push(PassDeclaration {
                name: "fill".to_owned(),
                kind: PassKind::Compute(ComputePass {
                    kernel: DeclaredKernel {
                        kernel_id: compute_kernel_id.clone(),
                        interface: Arc::new(KernelInterface::of_compute_kernel_bindings(
                            compute_kernel.host_inner().bindings(),
                        )),
                    },
                    group_count: [PICTURE_SIDE / 8, PICTURE_SIDE / 8, 1],
                    push_constants: Vec::new(),
                    uniform_buffers: Vec::new(),
                }),
                accesses: vec![
                    ResourceAccess::of(
                        storage_image,
                        AccessUsage::StorageImage {
                            binding: 0,
                            access: StorageAccess::Write,
                        },
                        PassStages::COMPUTE_SHADER,
                    )
                    .of_subresources(level_0_of_layer_0.clone()),
                ],
            })?;
            bound.push(PassDeclaration {
                name: "draw".to_owned(),
                kind: PassKind::Raster(RasterPass {
                    draws: None,
                    kernel: DeclaredKernel {
                        kernel_id: graphics_kernel_id.clone(),
                        interface: Arc::new(KernelInterface::of_graphics_kernel_bindings(
                            &graphics_kernel.bindings(),
                        )),
                    },
                    draw: RasterDraw::Draw(DrawCall {
                        vertex_count: 3,
                        instance_count: 1,
                        first_vertex: 0,
                        first_instance: 0,
                        viewport: None,
                        scissor: None,
                    }),
                    index_ranges: None,
                    meshes: None,
                    extent: (PICTURE_SIDE, PICTURE_SIDE),
                    push_constants: Vec::new(),
                    uniform_buffers: Vec::new(),
                }),
                accesses: vec![
                    ResourceAccess::of(
                        storage_image,
                        AccessUsage::StorageImage {
                            binding: 0,
                            access: StorageAccess::Read,
                        },
                        PassStages::FRAGMENT_SHADER,
                    )
                    .of_subresources(level_0_of_layer_0),
                    ResourceAccess::target(
                        drawn_picture,
                        AccessUsage::ColorTarget { location: 0 },
                        LoadOp::Clear(ClearValue::Color([0.0; 4])),
                    ),
                ],
            })?;
            let passes = host.lower_the_pass_list(&bound)?;
            let in_flight = host.submit_the_lowered_passes(&passes, None)?;
            host.wait_for_the_pass_list(in_flight)?;
            Ok((storage_texture, drawn_texture, passes, bound))
        })
        .expect("a list of a compute pass and a raster pass reading what it wrote runs");

    let drawn = super::super::super::registered_texture_readback_test_fixture::bytes_of_a_registered_texture(
        sandbox.host_inner(),
        &drawn_surface_id,
        4,
    );
    for (pixel_index, pixel) in drawn.as_chunks::<4>().0.iter().enumerate() {
        assert_eq!(
            *pixel,
            [WRITTEN_SHADE, WRITTEN_SHADE, WRITTEN_SHADE, 255],
            "pixel {pixel_index} of the drawn picture holds what the compute pass wrote"
        );
    }
    if let Some(validation_counts_before) = validation_counts_before {
        let validation_counts_after = sandbox
            .host_inner()
            .device()
            .inner
            .validation_layer_message_counts()
            .expect("the messenger stays installed for the whole test");
        assert_eq!(
            validation_counts_after.error_count, validation_counts_before.error_count,
            "the list raised a validation error — under synchronization validation, the raster \
             pass reading the storage image with no barrier after the compute pass's write"
        );
    }
    for surface_id in [&storage_surface_id, &drawn_surface_id] {
        sandbox.host_inner().unregister_texture(surface_id);
    }
    drop(held);
}

/// Writes two triangles over the left half of the target, one `float2`
/// position per vertex, into the buffer the raster pass fetches vertices from.
const WRITE_THE_LEFT_HALF_TRIANGLES_SLANG: &str = "\
[[vk::binding(0, 0)]] RWStructuredBuffer<float2> written_positions;
[numthreads(6, 1, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {
    float2 corners[6] = {
        float2(-1.0, -1.0), float2(0.0, -1.0), float2(0.0, 1.0),
        float2(-1.0, -1.0), float2(0.0, 1.0), float2(-1.0, 1.0)
    };
    written_positions[invocation.x] = corners[invocation.x];
}
";

/// The vertices the compute pass writes: two triangles.
const LEFT_HALF_TRIANGLE_VERTEX_COUNT: u32 = 6;

/// A compute pass writes a buffer and the first raster pass of the same list
/// fetches its vertices from it: the raster pass barriers the buffer before
/// the vertex fetch, so the drawn picture covers the left half the written
/// vertices describe, and synchronization validation finds no hazard between
/// the write and the fetch.
///
/// Mental-revert: barriering geometry only once an earlier raster pass was
/// recorded leaves nothing ordering the compute write before the first raster
/// pass's vertex fetch, which synchronization validation reports as a read
/// after write.
#[test]
fn the_first_raster_pass_fetches_vertices_an_earlier_compute_pass_wrote() {
    use crate::core::rhi::{Buffer, BufferUsages};
    use crate::vulkan::rhi::HostVulkanBuffer;

    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a raster pass fetches vertices a compute pass wrote: no GPU — skipping");
        return;
    };
    let validation_counts_before = sandbox
        .host_inner()
        .device()
        .inner
        .validation_layer_message_counts();
    let registry = EscalateHandleRegistry::new();
    let graphics_kernel_id =
        super::geometry_buffer_draw_tests::register_position_attribute_kernel(&sandbox, &registry);
    let drawn_surface_id = format!("vertices-drawn-{}", uuid::Uuid::new_v4().simple());

    let held = sandbox
        .escalate(|full| {
            let host = full.host_inner();
            let spirv = host.compile_slang_shader_source_to_spirv(
                WRITE_THE_LEFT_HALF_TRIANGLES_SLANG,
                ShaderCompilationTargetStage::Compute,
                "main",
                "write_the_left_half_triangles",
            )?;
            let (_, compute_kernel) =
                full.create_or_reuse_compute_kernel(&spirv, 0, &[], "main", &[])?;
            let graphics_kernel = full
                .graphics_kernel_by_id(&graphics_kernel_id)
                .expect("the graphics kernel just registered");

            let positions =
                Buffer::from_host_vulkan_buffer(Arc::new(HostVulkanBuffer::new_geometry_for(
                    &host.device().inner,
                    u64::from(LEFT_HALF_TRIANGLE_VERTEX_COUNT) * 8,
                    BufferUsages::STORAGE | BufferUsages::VERTEX,
                )?));
            let drawn_texture = full.acquire_texture(
                &TexturePoolDescriptor::new(PICTURE_SIDE, PICTURE_SIDE, TextureFormat::Rgba8Unorm)
                    .with_usage(TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC),
            )?;
            full.register_texture_left_as(
                &drawn_surface_id,
                drawn_texture.texture().clone(),
                TextureAccessLeft::never_written(),
            );
            let drawn_registration =
                full.resolve_texture_registration_by_surface_id(&drawn_surface_id, None, 0, 0)?;

            let mut bound = PassListBoundForOneSubmission::default();
            let written_positions = bound.resource_of_the_surface(
                "positions the compute pass writes",
                BoundResource::StorageBuffer(positions.clone()),
            );
            let fetched_positions = bound.resource_of_the_surface(
                "positions the raster pass fetches",
                BoundResource::GeometryBuffer(positions.clone()),
            );
            let drawn_picture = bound.resource_of_the_surface(
                &drawn_surface_id,
                BoundResource::Texture(drawn_registration.clone()),
            );
            let compute_kernel_id = bound.bind_the_kernel(
                "write the left half triangles",
                BoundKernel::Compute(Arc::clone(&compute_kernel)),
            );
            let graphics_kernel_id = bound.bind_the_kernel(
                &graphics_kernel_id,
                BoundKernel::Graphics(Arc::clone(&graphics_kernel)),
            );
            bound.push(PassDeclaration {
                name: "write the vertices".to_owned(),
                kind: PassKind::Compute(ComputePass {
                    kernel: DeclaredKernel {
                        kernel_id: compute_kernel_id.clone(),
                        interface: Arc::new(KernelInterface::of_compute_kernel_bindings(
                            compute_kernel.host_inner().bindings(),
                        )),
                    },
                    group_count: [1, 1, 1],
                    push_constants: Vec::new(),
                    uniform_buffers: Vec::new(),
                }),
                accesses: vec![ResourceAccess::of(
                    written_positions,
                    AccessUsage::StorageBuffer {
                        binding: 0,
                        access: StorageAccess::Write,
                    },
                    PassStages::COMPUTE_SHADER,
                )],
            })?;
            bound.push(PassDeclaration {
                name: "draw the vertices".to_owned(),
                kind: PassKind::Raster(RasterPass {
                    draws: None,
                    kernel: DeclaredKernel {
                        kernel_id: graphics_kernel_id.clone(),
                        interface: Arc::new(KernelInterface::of_graphics_kernel_bindings(
                            &graphics_kernel.bindings(),
                        )),
                    },
                    draw: RasterDraw::Draw(DrawCall {
                        vertex_count: LEFT_HALF_TRIANGLE_VERTEX_COUNT,
                        instance_count: 1,
                        first_vertex: 0,
                        first_instance: 0,
                        viewport: None,
                        scissor: None,
                    }),
                    index_ranges: None,
                    meshes: None,
                    extent: (PICTURE_SIDE, PICTURE_SIDE),
                    push_constants: Vec::new(),
                    uniform_buffers: Vec::new(),
                }),
                accesses: vec![
                    ResourceAccess::of(
                        fetched_positions,
                        AccessUsage::VertexBuffer {
                            binding: 0,
                            byte_offset: 0,
                        },
                        PassStages::VERTEX_INPUT,
                    ),
                    ResourceAccess::target(
                        drawn_picture,
                        AccessUsage::ColorTarget { location: 0 },
                        LoadOp::Clear(ClearValue::Color([0.0; 4])),
                    ),
                ],
            })?;
            let passes = host.lower_the_pass_list(&bound)?;
            let in_flight = host.submit_the_lowered_passes(&passes, None)?;
            host.wait_for_the_pass_list(in_flight)?;
            Ok((positions, drawn_texture, passes, bound))
        })
        .expect("a list of a compute pass and a raster pass fetching what it wrote runs");

    let drawn = super::super::super::registered_texture_readback_test_fixture::bytes_of_a_registered_texture(
        sandbox.host_inner(),
        &drawn_surface_id,
        4,
    );
    for (pixel_index, pixel) in drawn.as_chunks::<4>().0.iter().enumerate() {
        let column = pixel_index as u32 % PICTURE_SIDE;
        let expected = if column < PICTURE_SIDE / 2 {
            [255, 0, 0, 255]
        } else {
            [0, 0, 0, 0]
        };
        assert_eq!(
            *pixel, expected,
            "pixel {pixel_index} of the drawn picture is covered as the written vertices say"
        );
    }
    if let Some(validation_counts_before) = validation_counts_before {
        let validation_counts_after = sandbox
            .host_inner()
            .device()
            .inner
            .validation_layer_message_counts()
            .expect("the messenger stays installed for the whole test");
        assert_eq!(
            validation_counts_after.error_count, validation_counts_before.error_count,
            "the list raised a validation error — under synchronization validation, the raster \
             pass fetching vertices with no barrier after the compute pass's write"
        );
    }
    sandbox.host_inner().unregister_texture(&drawn_surface_id);
    drop(held);
}
