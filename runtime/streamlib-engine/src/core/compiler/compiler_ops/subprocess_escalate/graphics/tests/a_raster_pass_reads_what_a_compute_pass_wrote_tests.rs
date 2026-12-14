// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A raster pass reading a storage image an earlier compute pass of its list
//! wrote, the image already in the layout the read takes.

use std::sync::Arc;

use super::*;
use crate::core::context::pass_declaration::{
    AccessUsage, ClearValue, ComputePass, DeclaredKernel, KernelInterface, LoadOp, PassDeclaration,
    PassKind, PassStages, RasterDraw, RasterPass, ResourceAccess, StorageAccess, SubresourceRange,
};
use crate::core::context::{BoundKernel, BoundResource, PassListBoundForOneSubmission};
use crate::core::rhi::{DrawCall, VulkanLayout};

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
                full.register_texture_with_layout(
                    surface_id,
                    texture.texture().clone(),
                    VulkanLayout::UNDEFINED,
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
            let compute_kernel_id = "fill the storage image";
            bound.bind_the_kernel(compute_kernel_id, || {
                BoundKernel::Compute(Arc::clone(&compute_kernel))
            });
            bound.bind_the_kernel(&graphics_kernel_id, || {
                BoundKernel::Graphics(Arc::clone(&graphics_kernel))
            });
            let level_0_of_layer_0 = SubresourceRange::level_of_layer(0, 0);
            bound.push(PassDeclaration {
                name: "fill".to_owned(),
                kind: PassKind::Compute(ComputePass {
                    kernel: DeclaredKernel {
                        kernel_id: compute_kernel_id.to_owned(),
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
            let in_flight = host.submit_the_lowered_passes(&passes)?;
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
