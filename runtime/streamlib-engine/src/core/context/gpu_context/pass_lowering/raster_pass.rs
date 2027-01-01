// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A raster pass lowered: every binding of its draw staged, and its targets
//! resolved.

use super::*;

impl GpuContext {
    pub(super) fn lower_a_raster_pass(
        &self,
        bound: &PassListBoundForOneSubmission,
        raster: &RasterPass,
        accesses: &[ResourceAccess],
    ) -> Result<LoweredRasterPass> {
        let BoundKernel::Graphics(kernel) = bound.kernel(&raster.kernel.kernel_id)? else {
            return Err(Error::GpuError(format!(
                "kernel {:?} is a compute kernel, which a raster pass cannot draw",
                raster.kernel.kernel_id
            )));
        };
        let depth_a_never_written_target_clears_to = kernel
            .depth_stencil()
            .depth_a_never_written_target_clears_to();
        let mut draw_bindings = kernel.begin_draw();
        let mut storage_images_written = Vec::new();
        let mut bound_storage_buffers = Vec::new();
        let mut geometry_buffers = Vec::new();
        let mut depth_target = None;
        let mut color_targets_by_location: Vec<(u32, LoweredTarget<[f32; 4]>)> = Vec::new();
        for access in accesses {
            let ResourceBoundUnderItsSurfaceId {
                surface_id,
                resource,
            } = bound.bound_of_the_access(access)?.as_ref();
            match (access.usage, resource) {
                (
                    AccessUsage::SampledRead { binding, element },
                    BoundResource::Texture(registration),
                ) => {
                    draw_bindings.set_sampled_texture_element(
                        binding,
                        element,
                        registration.texture(),
                    )?;
                }
                (
                    AccessUsage::StorageImage { binding, .. },
                    BoundResource::Texture(registration),
                ) => {
                    draw_bindings.set_storage_image(binding, registration.texture())?;
                    if access.usage.writes() {
                        storage_images_written.push(registration.clone());
                    }
                }
                (
                    AccessUsage::StorageBuffer { binding, .. },
                    BoundResource::StorageBuffer(buffer) | BoundResource::GeometryBuffer(buffer),
                ) => {
                    draw_bindings.set_storage_buffer(binding, buffer)?;
                    bound_storage_buffers.push(LoweredBoundStorageBuffer::of_the_access(
                        buffer,
                        access.usage,
                    ));
                }
                (
                    AccessUsage::VertexBuffer {
                        binding,
                        byte_offset,
                    },
                    BoundResource::GeometryBuffer(buffer),
                ) => {
                    draw_bindings.set_vertex_buffer(binding, buffer, byte_offset)?;
                    geometry_buffers.push(buffer.clone());
                }
                (
                    AccessUsage::IndexBuffer {
                        byte_offset,
                        index_type,
                    },
                    BoundResource::GeometryBuffer(buffer),
                ) => {
                    draw_bindings.set_index_buffer(buffer, byte_offset, index_type)?;
                    geometry_buffers.push(buffer.clone());
                }
                (AccessUsage::ColorTarget { location }, BoundResource::Texture(registration)) => {
                    color_targets_by_location.push((
                        location,
                        lowered_target(
                            surface_id,
                            registration,
                            access,
                            [0.0; 4],
                            color_clear_value,
                        )?,
                    ));
                }
                (
                    usage @ (AccessUsage::DepthTarget | AccessUsage::DepthTargetOnlyTested),
                    BoundResource::Texture(registration),
                ) => {
                    if usage == AccessUsage::DepthTargetOnlyTested
                        && kernel.depth_stencil().writes_depth()
                    {
                        return Err(Error::GpuError(format!(
                            "kernel {:?} writes the depth of what it draws, and {usage} is \
                             surface {surface_id:?}",
                            raster.kernel.kernel_id
                        )));
                    }
                    depth_target = Some(lowered_target(
                        surface_id,
                        registration,
                        access,
                        depth_a_never_written_target_clears_to,
                        depth_clear_value,
                    )?);
                }
                (AccessUsage::ShadingRates, BoundResource::Texture(registration)) => {
                    draw_bindings.set_shading_rates(registration.texture())?;
                }
                (usage, _) => {
                    return Err(Error::GpuError(format!(
                        "{usage} names surface {surface_id:?}, which a raster pass cannot use so"
                    )));
                }
            }
        }
        color_targets_by_location.sort_by_key(|(location, _)| *location);
        let mut color_targets = Vec::with_capacity(color_targets_by_location.len());
        for (expected, (location, target)) in color_targets_by_location.into_iter().enumerate() {
            if location as usize != expected {
                return Err(Error::GpuError(format!(
                    "the pass's color targets skip location {expected}; its pipeline writes one \
                     target at each location from 0"
                )));
            }
            color_targets.push(target);
        }
        // A kernel that declares push constants must be given them even when
        // the payload is empty, so the size mismatch is refused rather than
        // the draw running against nothing.
        if kernel.push_constant_size() > 0 || !raster.push_constants.is_empty() {
            draw_bindings.set_push_constants(&raster.push_constants)?;
        }
        if let Some(ranges) = &raster.index_ranges {
            draw_bindings.set_index_ranges(Arc::clone(ranges));
        }
        if let Some(meshes) = &raster.meshes {
            draw_bindings.count_apart(Arc::clone(meshes));
        }
        for uniform_buffer in &raster.uniform_buffers {
            draw_bindings
                .set_uniform_bytes(uniform_buffer.binding, uniform_buffer.bytes.clone())?;
        }
        Ok(LoweredRasterPass {
            draw_bindings,
            storage_images_written,
            bound_storage_buffers,
            geometry_buffers,
            color_targets,
            depth_target,
            extent: raster.extent,
            draw: match raster.draw {
                RasterDraw::Draw(draw) => OffscreenDraw::Draw(draw),
                RasterDraw::DrawIndexed(draw) => OffscreenDraw::DrawIndexed(draw),
            },
        })
    }
}

/// The color `clear` holds; `None` for a depth.
pub(super) fn color_clear_value(clear: ClearValue) -> Option<[f32; 4]> {
    match clear {
        ClearValue::Color(color) => Some(color),
        ClearValue::Depth(_) => None,
    }
}

/// The depth `clear` holds; `None` for a color.
pub(super) fn depth_clear_value(clear: ClearValue) -> Option<f32> {
    match clear {
        ClearValue::Depth(depth) => Some(depth),
        ClearValue::Color(_) => None,
    }
}

/// The target `access` of `registration`, resolved for `surface_id`, names:
/// one mip level of one array layer. How it starts and what is stored of it is
/// its graph's to say; where the graph clears one its pass does not, it is
/// cleared to `where_never_written`.
pub(super) fn lowered_target<V: Copy>(
    surface_id: &str,
    registration: &TextureRegistration,
    access: &ResourceAccess,
    where_never_written: V,
    value_of: impl Fn(ClearValue) -> Option<V>,
) -> Result<LoweredTarget<V>> {
    let subresources = &access.subresources;
    if subresources.mip_levels.len() != 1 || subresources.array_layers.len() != 1 {
        return Err(Error::GpuError(format!(
            "{} of surface {surface_id:?} names {subresources}; a target is one mip level of one \
             array layer",
            access.usage
        )));
    }
    let cleared_to = match access.load {
        Some(LoadOp::Clear(clear)) => value_of(clear).ok_or_else(|| {
            Error::GpuError(format!(
                "{} of surface {surface_id:?} is cleared to a value of another kind of target",
                access.usage
            ))
        })?,
        Some(LoadOp::Load | LoadOp::DontCare) | None => where_never_written,
    };
    Ok(LoweredTarget {
        registration: registration.clone(),
        mip_level: subresources.mip_levels.start,
        array_layer: subresources.array_layers.start,
        cleared_to,
    })
}
