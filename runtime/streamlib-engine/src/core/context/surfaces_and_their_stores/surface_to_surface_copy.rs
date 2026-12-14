// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The engine's one surface-to-surface copy: any backing pair, same format
//! and extent, no conversion.

use crate::core::context::surfaces_and_their_stores::surface_backing_resolution::ResolvedSurfaceBacking;
use crate::core::context::texture_pools_and_rings::texture_registration::TextureLayoutSettledByThisCopy;
use crate::core::context::{GpuContext, TextureRegistration};
use crate::core::error::{Error, Result};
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
    /// it holds pixels yet is the caller's to check: a draw batch's copy may
    /// read what the batch's own draws write.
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

    /// Refuse a source texture never written, which holds no pixels to copy:
    /// neither before the recording nor, recorded in a draw batch, by what the
    /// batch records ahead of the copy, as `written_in_the_batch` answers. A
    /// read in the batch, which moves the layout too, is no write.
    fn refuse_a_source_never_written(
        &self,
        written_in_the_batch: Option<&dyn Fn(&TextureRegistration) -> bool>,
    ) -> Result<()> {
        if let ResolvedSurfaceBacking::RegisteredTexture(registration) = &self.backing
            && registration.layout_a_reader_barriers_from() == VulkanLayout::UNDEFINED
            && !written_in_the_batch.is_some_and(|written| written(registration))
        {
            return Err(Error::GpuError(format!(
                "surface {} has never been written, so it holds no pixels to copy",
                self.surface_id
            )));
        }
        Ok(())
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

/// The layout a draw batch's recording left each texture's image in so
/// far, where it did; `None` for a recording of the copy alone.
type LayoutsDuringTheRecording<'a> =
    Option<&'a dyn Fn(&TextureRegistration) -> Option<VulkanLayout>>;

/// Where a copy finds `registration`'s texture: in the layout the recording
/// left its image in, where it did, else `registered`, the layout its
/// registration last recorded.
fn layout_of(
    registration: &TextureRegistration,
    registered: VulkanLayout,
    during_the_recording: LayoutsDuringTheRecording<'_>,
) -> VulkanLayout {
    during_the_recording
        .and_then(|layout_left_by_the_draws| layout_left_by_the_draws(registration))
        .unwrap_or(registered)
}

/// Record the copy the two backings need, answering the destination
/// texture's settled layout when there is one — a source always comes back
/// to the layout it was in.
fn record_surface_to_surface_copy(
    recorder: &mut RhiCommandRecorder,
    source: &SurfaceToSurfaceCopyEndpoint,
    destination: &SurfaceToSurfaceCopyEndpoint,
    during_the_recording: LayoutsDuringTheRecording<'_>,
) -> Result<Option<TextureLayoutSettledByThisCopy>> {
    let (pixel_width, pixel_height) = source.pixel_extent;
    let whole_image = ImageCopyRegion::tightly_packed(pixel_width, pixel_height);
    match (&source.backing, &destination.backing) {
        (
            ResolvedSurfaceBacking::PixelBuffer(source_buffer),
            ResolvedSurfaceBacking::PixelBuffer(destination_buffer),
        ) => {
            recorder.record_buffer_barrier_before_a_transfer_read(source_buffer)?;
            recorder.record_copy_buffer_to_buffer(
                source_buffer,
                destination_buffer,
                source_buffer.plane_size(0),
            )?;
            recorder.record_buffer_barrier_publishing_a_transfer_write(destination_buffer)?;
            Ok(None)
        }
        (
            ResolvedSurfaceBacking::PixelBuffer(source_buffer),
            ResolvedSurfaceBacking::RegisteredTexture(destination_registration),
        ) => {
            let destination_texture = destination_registration.texture();
            recorder.record_buffer_barrier_before_a_transfer_read(source_buffer)?;
            let settled_layout = recorder.record_image_write_as_transfer_destination(
                destination_texture,
                layout_of(
                    destination_registration,
                    destination_registration.current_layout(),
                    during_the_recording,
                ),
                |recorder| {
                    recorder.record_copy_buffer_to_image(
                        source_buffer,
                        destination_texture,
                        VulkanLayout::TRANSFER_DST_OPTIMAL,
                        whole_image,
                    )
                },
            )?;
            Ok(Some(TextureLayoutSettledByThisCopy {
                registration: destination_registration.clone(),
                settled_layout,
            }))
        }
        (
            ResolvedSurfaceBacking::RegisteredTexture(source_registration),
            ResolvedSurfaceBacking::PixelBuffer(destination_buffer),
        ) => {
            let source_texture = source_registration.texture();
            recorder.record_image_read_as_transfer_source(
                source_texture,
                layout_of(
                    source_registration,
                    source_registration.layout_a_reader_barriers_from(),
                    during_the_recording,
                ),
                |recorder| {
                    recorder.record_copy_image_to_buffer(
                        source_texture,
                        VulkanLayout::TRANSFER_SRC_OPTIMAL,
                        destination_buffer,
                        whole_image,
                    )
                },
            )?;
            recorder.record_buffer_barrier_publishing_a_transfer_write(destination_buffer)?;
            Ok(None)
        }
        (
            ResolvedSurfaceBacking::RegisteredTexture(source_registration),
            ResolvedSurfaceBacking::RegisteredTexture(destination_registration),
        ) => {
            let settled_layout = recorder.record_copy_image_to_image(
                source_registration.texture(),
                layout_of(
                    source_registration,
                    source_registration.layout_a_reader_barriers_from(),
                    during_the_recording,
                ),
                destination_registration.texture(),
                layout_of(
                    destination_registration,
                    destination_registration.current_layout(),
                    during_the_recording,
                ),
            )?;
            Ok(Some(TextureLayoutSettledByThisCopy {
                registration: destination_registration.clone(),
                settled_layout,
            }))
        }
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

impl GpuContext {
    /// Copy `source_surface_id`'s pixels into `destination_surface_id`,
    /// returning once the copy has retired, with the destination texture
    /// whose layout it settled, if any, under the surface id it resolved
    /// under, for the caller to publish.
    pub(crate) fn copy_surface_to_surface(
        &self,
        source_surface_id: &str,
        destination_surface_id: &str,
    ) -> Result<Option<(String, TextureRegistration)>> {
        // Both backings stay resolved until the wait returns: nothing else
        // ties the registration check to the submit, and these are what keep
        // the two allocations alive while the GPU reads and writes them.
        let copy = self.resolve_a_surface_copy(source_surface_id, destination_surface_id)?;
        copy.source.refuse_a_source_never_written(None)?;

        let mut surface_to_surface_copy_recorder_slot =
            self.surface_to_surface_copy_recorder.lock();
        let recorder = match surface_to_surface_copy_recorder_slot.as_mut() {
            Some(recorder) => recorder,
            None => surface_to_surface_copy_recorder_slot
                .insert(self.create_command_recorder("surface_to_surface_copy")?),
        };
        recorder.begin()?;
        let settled =
            match record_surface_to_surface_copy(recorder, &copy.source, &copy.destination, None) {
                Ok(settled) => settled,
                Err(record_failure) => {
                    recorder.abort_recording();
                    return Err(record_failure);
                }
            };
        recorder.submit()?;
        // Between the submit and the wait: once the queue holds the
        // recording the transitions belong to the GPU, and a failed wait must
        // not leave the tracked layouts describing a state it has left.
        if let Some(settled) = &settled {
            settled.registration.update_layout(settled.settled_layout);
        }
        recorder.wait_for_completion()?;
        drop(surface_to_surface_copy_recorder_slot);

        Ok(settled.map(|settled| (destination_surface_id.to_string(), settled.registration)))
    }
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
    /// draw batch resolves each surface through once, so a surface a copy and
    /// a draw both name is one image whose layout the recording tracks.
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

    /// Record the copy in a draw batch's recording, each texture it names
    /// found where `layout_so_far` says the recording left its image, where
    /// it did; answers the destination texture's settled layout. Refuses a
    /// source texture nothing has written, before the batch or, as
    /// `written_in_the_batch` answers, in it.
    pub(crate) fn record_in_a_batch(
        &self,
        recorder: &mut RhiCommandRecorder,
        layout_so_far: &dyn Fn(&TextureRegistration) -> Option<VulkanLayout>,
        written_in_the_batch: &dyn Fn(&TextureRegistration) -> bool,
    ) -> Result<Option<TextureLayoutSettledByThisCopy>> {
        self.source
            .refuse_a_source_never_written(Some(written_in_the_batch))?;
        record_surface_to_surface_copy(
            recorder,
            &self.source,
            &self.destination,
            Some(layout_so_far),
        )
    }
}

impl GpuContext {
    /// Resolve a copy of `source_surface_id` into `destination_surface_id`:
    /// each side resolved, the source taking a transfer read and the
    /// destination a write-back, and the two neither one allocation nor of
    /// differing pixels. A draw batch records it after its draws, whose
    /// writes its source may hold; [`Self::copy_surface_to_surface`] records
    /// it alone, once its source holds pixels.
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

impl crate::core::context::GpuContextLimitedAccess {
    /// See [`GpuContext::copy_surface_to_surface`].
    pub(crate) fn copy_surface_to_surface(
        &self,
        source_surface_id: &str,
        destination_surface_id: &str,
    ) -> Result<Option<(String, TextureRegistration)>> {
        self.host_inner()
            .copy_surface_to_surface(source_surface_id, destination_surface_id)
    }
}
