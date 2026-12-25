// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! An Image input of a shader node island resolved for one evaluation: what its frame is bound
//! as, and the refusal of a frame no shader node takes.

use std::sync::Arc;

use crate::core::compiler::compiler_ops::shader_node_program::{
    ShaderNodeImageInputBacking, ShaderNodeImageInputExtent, a_shader_node_takes_an_image_of,
};
use crate::core::context::surfaces_and_their_stores::surface_backing_resolution::ResolvedSurfaceBacking;
use crate::core::context::{
    GpuContext, SurfaceBoundKernelBindingResource, SurfaceClaimedAgainstProducerReuse,
};
use crate::core::error::{Error, Result};
use crate::core::rhi::{Buffer, TextureFormat};
use streamlib_ipc_types::ImageFrameDescriptorBody;

/// One Image input resolved for an evaluation: what it is bound as, and the
/// claim that keeps its frame from its producer's reuse until the GPU has
/// run the dispatch.
pub(super) struct ImageInputResolvedForOneEvaluation {
    pub(super) format: TextureFormat,
    pub(super) backing: ShaderNodeImageInputBacking,
    pub(super) extent: ShaderNodeImageInputExtent,
    pub(super) surface_id: String,
    pub(super) surface_bound_resource: SurfaceBoundKernelBindingResource,
    pub(super) claim_against_producer_reuse: SurfaceClaimedAgainstProducerReuse,
}

/// The refusal of an Image input frame of `format` a shader node does not
/// take, naming what goes in front of the input.
pub(crate) fn refusal_of_an_image_a_shader_node_does_not_take(
    node_name: &str,
    port: &str,
    format: Option<TextureFormat>,
    format_wire_value: u32,
) -> Error {
    let named_format = format.map_or_else(
        || format!("an unknown texture format ({format_wire_value})"),
        |format| format.wire_name().to_string(),
    );
    let taken_formats: Vec<&str> = TextureFormat::EVERY_FORMAT
        .into_iter()
        .filter(|format| a_shader_node_takes_an_image_of(*format))
        .map(|format| format.wire_name())
        .collect();
    let named_taken_formats = match taken_formats.split_last() {
        Some((last, [])) => (*last).to_string(),
        Some((last, rest)) => format!("{} or {last}", rest.join(", ")),
        None => String::new(),
    };
    Error::PortError(format!(
        "shader node `{node_name}`: input `{port}` carries a {named_format} Image, and a shader \
         node takes {named_taken_formats} Images. To fix: put a node that converts its Image to \
         rgba8_unorm in front of `{port}`"
    ))
}

/// Resolve the frame `image` at input `port` of shader node `node_name`, claimed against its
/// producer's reuse; refused by name where a shader node does not take its format.
pub(super) fn resolve_one_image_input(
    gpu: &GpuContext,
    node_name: &str,
    port: &str,
    image: &ImageFrameDescriptorBody,
) -> Result<ImageInputResolvedForOneEvaluation> {
    let format = TextureFormat::from_repr_value(image.format);
    let refuse =
        || refusal_of_an_image_a_shader_node_does_not_take(node_name, port, format, image.format);
    let Some(format) = format.filter(|format| a_shader_node_takes_an_image_of(*format)) else {
        return Err(refuse());
    };
    let surface_id = gpu.published_frame_id_of_the_gpu_pool_slot_frame(&image.slot)?;
    let claim_against_producer_reuse = gpu.claim_surface_against_producer_reuse(&surface_id)?;
    let (backing, surface_bound_resource, row_pitch_in_pixels) = match gpu
        .resolve_device_export_source(&surface_id)?
    {
        ResolvedSurfaceBacking::RegisteredTexture(registration) => (
            ShaderNodeImageInputBacking::of_a_registered_texture_of(format).ok_or_else(refuse)?,
            SurfaceBoundKernelBindingResource::SampledTexture(registration),
            image.width,
        ),
        ResolvedSurfaceBacking::PixelBuffer(pixel_buffer) => {
            let backing =
                ShaderNodeImageInputBacking::of_a_pixel_buffer_of(format).ok_or_else(refuse)?;
            let bytes_per_pixel = u64::from(format.bytes_per_pixel());
            let row_pitch_in_pixels = u32::try_from(
                pixel_buffer.plane_size(0)
                    / (u64::from(image.height.max(1)) * bytes_per_pixel.max(1)),
            )
            .unwrap_or(image.width)
            .max(image.width);
            (
                backing,
                SurfaceBoundKernelBindingResource::StorageBuffer(Buffer::from_host_vulkan_buffer(
                    Arc::clone(&pixel_buffer.buffer_ref().inner),
                )),
                row_pitch_in_pixels,
            )
        }
        ResolvedSurfaceBacking::StorageBuffer(_) => {
            return Err(
                ResolvedSurfaceBacking::refusal_of_pixels_from_a_storage_buffer(&surface_id),
            );
        }
    };
    Ok(ImageInputResolvedForOneEvaluation {
        format,
        backing,
        extent: ShaderNodeImageInputExtent {
            width: image.width,
            height: image.height,
            row_pitch_in_pixels,
        },
        surface_id,
        surface_bound_resource,
        claim_against_producer_reuse,
    })
}
