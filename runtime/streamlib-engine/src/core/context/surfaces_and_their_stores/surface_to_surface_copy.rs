// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The engine's one surface-to-surface copy: any backing pair, same format
//! and extent, no conversion. A block-compressed texture counts as the picture
//! of its blocks, as [`BlocksOfEveryMipLevel`] lays them out.

use crate::core::context::surfaces_and_their_stores::surface_backing_resolution::ResolvedSurfaceBacking;
use crate::core::context::{GpuContext, TextureRegistration};
use crate::core::error::{Error, Result};
use crate::core::rhi::{BlocksOfEveryMipLevel, Texture};
use crate::vulkan::rhi::{ImageCopyRegion, RhiCommandRecorder};
use streamlib_consumer_rhi::{PixelFormat, VulkanLayout};

/// One side of a copy, resolved and measured.
struct SurfaceToSurfaceCopyEndpoint {
    surface_id: String,
    backing: ResolvedSurfaceBacking,
    pixel_format: PixelFormat,
    pixel_extent: (u32, u32),
}

impl SurfaceToSurfaceCopyEndpoint {
    /// The source, refused when its texture takes no transfer read. Whether
    /// it holds pixels yet is the caller's to check: a copy may read what a
    /// pass ahead of it in its pass list writes.
    fn resolve_readable_source(gpu: &GpuContext, surface_id: &str) -> Result<Self> {
        let source = Self::resolve(gpu, surface_id)?;
        if let ResolvedSurfaceBacking::RegisteredTexture(registration) = &source.backing
            && !registration.texture().supports_transfer_read()
        {
            return Err(Error::GpuError(format!(
                "surface {surface_id}'s texture was allocated without \"copy_src\" usage, so \
                 no copy may read it"
            )));
        }
        Ok(source)
    }

    fn resolve_destination(gpu: &GpuContext, surface_id: &str) -> Result<Self> {
        let destination = Self::resolve(gpu, surface_id)?;
        if !gpu.resolved_backing_takes_a_write_back(surface_id, &destination.backing) {
            return Err(destination_takes_no_write_back(surface_id));
        }
        Ok(destination)
    }

    fn resolve(gpu: &GpuContext, surface_id: &str) -> Result<Self> {
        gpu.refuse_a_retired_frame_id(surface_id)?;
        let backing = gpu.resolve_device_export_source(surface_id)?;
        Self::measured(surface_id, backing)
    }

    /// `backing`, resolved for `surface_id`, with the pixels it holds
    /// measured, refused when it holds none a copy can read or write.
    fn measured(surface_id: &str, backing: ResolvedSurfaceBacking) -> Result<Self> {
        if let ResolvedSurfaceBacking::RegisteredTexture(registration) = &backing
            && let Some(blocks) = BlocksOfEveryMipLevel::of_the_texture(registration.texture())
        {
            return Ok(Self {
                surface_id: surface_id.to_owned(),
                pixel_format: BlocksOfEveryMipLevel::PIXEL_FORMAT,
                pixel_extent: blocks.pixel_extent(),
                backing,
            });
        }
        let (pixel_format, bytes_per_pixel) = backing
            .one_plane_pixel_format_and_bytes_per_pixel(surface_id)
            .map_err(|refusal| {
                Error::GpuError(format!("surface {surface_id} cannot be copied: {refusal}"))
            })?;
        let pixel_extent = backing.pixel_extent(surface_id)?;
        if let ResolvedSurfaceBacking::PixelBuffer(pixel_buffer) = &backing {
            let tightly_packed_byte_size =
                u64::from(pixel_extent.0) * u64::from(pixel_extent.1) * u64::from(bytes_per_pixel);
            if pixel_buffer.plane_size(0) != tightly_packed_byte_size {
                return Err(Error::GpuError(format!(
                    "surface {surface_id} is a {}x{} {pixel_format:?} buffer of {} bytes, not the \
                     {tightly_packed_byte_size} its rows would fill tightly packed; a copy reads \
                     rows as tightly packed and would shear the image",
                    pixel_extent.0,
                    pixel_extent.1,
                    pixel_buffer.plane_size(0),
                )));
            }
        }
        Ok(Self {
            surface_id: surface_id.to_owned(),
            backing,
            pixel_format,
            pixel_extent,
        })
    }
}

/// Refuse a pair that resolves to one allocation — a frame id and its pool
/// slot are two spellings of one buffer, and a copy onto itself overlaps
/// its own source.
fn refuse_a_pair_that_is_one_allocation(
    source: &SurfaceToSurfaceCopyEndpoint,
    destination: &SurfaceToSurfaceCopyEndpoint,
) -> Result<()> {
    use crate::host_rhi::HostTextureExt as _;
    use crate::vulkan::rhi::VulkanBufferLike as _;

    let one_allocation = match (&source.backing, &destination.backing) {
        (
            ResolvedSurfaceBacking::PixelBuffer(source_buffer),
            ResolvedSurfaceBacking::PixelBuffer(destination_buffer),
        ) => source_buffer.vk_buffer() == destination_buffer.vk_buffer(),
        (
            ResolvedSurfaceBacking::RegisteredTexture(source_registration),
            ResolvedSurfaceBacking::RegisteredTexture(destination_registration),
        ) => source_registration
            .texture()
            .vulkan_inner()
            .image()
            .is_some_and(|image| {
                Some(image) == destination_registration.texture().vulkan_inner().image()
            }),
        _ => false,
    };
    if one_allocation {
        return Err(Error::GpuError(format!(
            "surfaces {} and {} are one allocation; a copy onto itself would read the pixels \
             it is overwriting",
            source.surface_id, destination.surface_id
        )));
    }
    Ok(())
}

/// Refuse a pair whose pixels differ in format or extent — the copy
/// converts and scales nothing.
///
/// Format identity is the one-buffer pixel shape the engine's export doors
/// present, so an `rgba` pixel buffer and an `rgba8_unorm` texture are one
/// format. Two textures compare their own formats as well: a buffer carries
/// no color encoding, but a texture does, and copying unorm bytes into an
/// sRGB image changes what they mean.
fn refuse_a_pair_whose_pixels_differ(
    source: &SurfaceToSurfaceCopyEndpoint,
    destination: &SurfaceToSurfaceCopyEndpoint,
) -> Result<()> {
    if source.pixel_format != destination.pixel_format {
        return Err(Error::GpuError(format!(
            "format mismatch: surface {} is {:?} and surface {} is {:?}; the copy converts no \
             format",
            source.surface_id,
            source.pixel_format,
            destination.surface_id,
            destination.pixel_format
        )));
    }
    if let (
        ResolvedSurfaceBacking::RegisteredTexture(source_registration),
        ResolvedSurfaceBacking::RegisteredTexture(destination_registration),
    ) = (&source.backing, &destination.backing)
    {
        let (source_format, destination_format) = (
            source_registration.texture().format(),
            destination_registration.texture().format(),
        );
        if source_format != destination_format {
            return Err(Error::GpuError(format!(
                "format mismatch: surface {} is {} and surface {} is {}; the copy converts no \
                 format",
                source.surface_id,
                source_format.wire_name(),
                destination.surface_id,
                destination_format.wire_name()
            )));
        }
    }
    if source.pixel_extent != destination.pixel_extent {
        return Err(Error::GpuError(format!(
            "extent mismatch: surface {} is {}x{} and surface {} is {}x{}; the copy scales \
             nothing",
            source.surface_id,
            source.pixel_extent.0,
            source.pixel_extent.1,
            destination.surface_id,
            destination.pixel_extent.0,
            destination.pixel_extent.1
        )));
    }
    Ok(())
}

/// Record the copy the two backings need, each texture in the transfer
/// layout its side of a copy is read or written in, behind the barriers of
/// the pass list recording it.
fn record_surface_to_surface_copy(
    recorder: &mut RhiCommandRecorder,
    source: &SurfaceToSurfaceCopyEndpoint,
    destination: &SurfaceToSurfaceCopyEndpoint,
) -> Result<()> {
    let regions_of = |texture: &Texture| match BlocksOfEveryMipLevel::of_the_texture(texture) {
        Some(blocks) => blocks.region_of_each_level().collect(),
        None => {
            let (pixel_width, pixel_height) = source.pixel_extent;
            vec![ImageCopyRegion::tightly_packed(pixel_width, pixel_height)]
        }
    };
    match (&source.backing, &destination.backing) {
        (
            ResolvedSurfaceBacking::PixelBuffer(source_buffer),
            ResolvedSurfaceBacking::PixelBuffer(destination_buffer),
        ) => recorder.record_copy_buffer_to_buffer(
            source_buffer,
            destination_buffer,
            source_buffer.plane_size(0),
        ),
        (
            ResolvedSurfaceBacking::PixelBuffer(source_buffer),
            ResolvedSurfaceBacking::RegisteredTexture(destination_registration),
        ) => {
            let destination_texture = destination_registration.texture();
            regions_of(destination_texture)
                .into_iter()
                .try_for_each(|region| {
                    recorder.record_copy_buffer_to_image(
                        source_buffer,
                        destination_texture,
                        VulkanLayout::TRANSFER_DST_OPTIMAL,
                        region,
                    )
                })
        }
        (
            ResolvedSurfaceBacking::RegisteredTexture(source_registration),
            ResolvedSurfaceBacking::PixelBuffer(destination_buffer),
        ) => {
            let source_texture = source_registration.texture();
            regions_of(source_texture)
                .into_iter()
                .try_for_each(|region| {
                    recorder.record_copy_image_to_buffer(
                        source_texture,
                        VulkanLayout::TRANSFER_SRC_OPTIMAL,
                        destination_buffer,
                        region,
                    )
                })
        }
        (
            ResolvedSurfaceBacking::RegisteredTexture(source_registration),
            ResolvedSurfaceBacking::RegisteredTexture(destination_registration),
        ) => recorder
            .host_inner_mut()
            .record_copy_image_to_image_in_transfer_layouts(
                source_registration.texture(),
                destination_registration.texture(),
            ),
        // `resolve` refuses a storage buffer by its pixel format before any
        // copy is recorded; this names it again rather than copying bytes as
        // an image.
        (ResolvedSurfaceBacking::StorageBuffer(_), _) => {
            Err(ResolvedSurfaceBacking::refusal_of_pixels_from_a_storage_buffer(&source.surface_id))
        }
        (_, ResolvedSurfaceBacking::StorageBuffer(_)) => Err(
            ResolvedSurfaceBacking::refusal_of_pixels_from_a_storage_buffer(
                &destination.surface_id,
            ),
        ),
    }
}

fn destination_takes_no_write_back(surface_id: &str) -> Error {
    Error::GpuError(format!(
        "surface {surface_id} cannot take a write-back: it is a pool member its producer still \
         owns, or a texture allocated without \"copy_dst\" usage, so nothing copied into it \
         would publish"
    ))
}

/// A surface-to-surface copy, both sides resolved and checked against each
/// other. Its two backings stay resolved while it is held, which keeps both
/// allocations alive until the recording that copies has retired.
pub(crate) struct ResolvedSurfaceCopy {
    source: SurfaceToSurfaceCopyEndpoint,
    destination: SurfaceToSurfaceCopyEndpoint,
}

impl ResolvedSurfaceCopy {
    /// A copy of `source`, resolved for `source_surface_id`, into
    /// `destination`, resolved for `destination_surface_id`: each side
    /// measured, and the two neither one allocation nor of differing pixels.
    /// What each side was resolved through is the caller's to have checked,
    /// as [`GpuContext::resolve_a_surface_copy`] checks it.
    pub(crate) fn between_resolved_backings(
        source_surface_id: &str,
        source: ResolvedSurfaceBacking,
        destination_surface_id: &str,
        destination: ResolvedSurfaceBacking,
    ) -> Result<Self> {
        let source = SurfaceToSurfaceCopyEndpoint::measured(source_surface_id, source)?;
        let destination =
            SurfaceToSurfaceCopyEndpoint::measured(destination_surface_id, destination)?;
        refuse_a_pair_that_is_one_allocation(&source, &destination)?;
        refuse_a_pair_whose_pixels_differ(&source, &destination)?;
        Ok(Self {
            source,
            destination,
        })
    }

    /// The source's surface id and texture registration, when the source is
    /// a texture.
    pub(crate) fn source_texture(&self) -> Option<(&str, &TextureRegistration)> {
        match &self.source.backing {
            ResolvedSurfaceBacking::RegisteredTexture(registration) => {
                Some((self.source.surface_id.as_str(), registration))
            }
            _ => None,
        }
    }

    /// The destination's surface id and texture registration, when the
    /// destination is a texture, for the layout its copy leaves to publish.
    pub(crate) fn destination_texture(&self) -> Option<(&str, &TextureRegistration)> {
        match &self.destination.backing {
            ResolvedSurfaceBacking::RegisteredTexture(registration) => {
                Some((self.destination.surface_id.as_str(), registration))
            }
            _ => None,
        }
    }

    /// The source's surface id and backing and the destination's, owned.
    pub(crate) fn into_surface_ids_and_backings(self) -> [(String, ResolvedSurfaceBacking); 2] {
        [
            (self.source.surface_id, self.source.backing),
            (self.destination.surface_id, self.destination.backing),
        ]
    }

    /// Take each texture side's registration from `registration_of`, which a
    /// pass list resolves each surface through once, so a surface a copy and
    /// any other pass of the list both name is one image whose layout the
    /// recording tracks.
    pub(crate) fn share_texture_registrations(
        &mut self,
        mut registration_of: impl FnMut(&str) -> Result<TextureRegistration>,
    ) -> Result<()> {
        for endpoint in [&mut self.source, &mut self.destination] {
            if let ResolvedSurfaceBacking::RegisteredTexture(registration) = &mut endpoint.backing {
                *registration = registration_of(&endpoint.surface_id)?;
            }
        }
        Ok(())
    }

    /// Refuse, before its barriers are recorded, a copy between two textures
    /// that no recorder may record. Whether the source holds pixels is the
    /// render graph's to refuse, which knows what the passes ahead of the copy
    /// wrote.
    pub(crate) fn refuse_what_no_recorder_copies(
        &self,
        recorder: &mut RhiCommandRecorder,
    ) -> Result<()> {
        let (Some((_, source)), Some((_, destination))) =
            (self.source_texture(), self.destination_texture())
        else {
            return Ok(());
        };
        recorder
            .host_inner_mut()
            .refuse_an_image_to_image_copy_it_cannot_record(
                source.texture(),
                VulkanLayout::TRANSFER_SRC_OPTIMAL,
                destination.texture(),
            )
    }

    /// Record the copy behind its pass's barriers, which left each texture it
    /// names in the transfer layout its side is copied in.
    pub(crate) fn record_in_the_transfer_layouts(
        &self,
        recorder: &mut RhiCommandRecorder,
    ) -> Result<()> {
        record_surface_to_surface_copy(recorder, &self.source, &self.destination)
    }
}

impl GpuContext {
    /// Resolve a copy of `source_surface_id` into `destination_surface_id`:
    /// each side resolved, the source taking a transfer read and the
    /// destination a write-back, and the two neither one allocation nor of
    /// differing pixels. A pass list records it wherever its caller placed
    /// it, its source holding pixels written before the list or by a pass
    /// ahead of it.
    pub(crate) fn resolve_a_surface_copy(
        &self,
        source_surface_id: &str,
        destination_surface_id: &str,
    ) -> Result<ResolvedSurfaceCopy> {
        let source =
            SurfaceToSurfaceCopyEndpoint::resolve_readable_source(self, source_surface_id)?;
        let destination =
            SurfaceToSurfaceCopyEndpoint::resolve_destination(self, destination_surface_id)?;
        refuse_a_pair_that_is_one_allocation(&source, &destination)?;
        refuse_a_pair_whose_pixels_differ(&source, &destination)?;
        Ok(ResolvedSurfaceCopy {
            source,
            destination,
        })
    }
}
