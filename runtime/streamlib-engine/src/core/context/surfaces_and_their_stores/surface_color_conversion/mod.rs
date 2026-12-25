// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The engine's color converter run on surfaces named by id: a YCbCr pixel
//! buffer — a camera's imported DMA-BUF, a decoder's output — converted into
//! an RGBA texture a project publishes; on Linux an RGBA texture converted into
//! a YUYV pixel buffer the CPU hands a V4L2 device; and on macOS an RGBA
//! texture converted into an adopted NV12 IOSurface an encoder reads.

use std::collections::HashMap;

use crate::core::color::{ColorSpaceKind, H273ColorVui};
use crate::core::context::TextureAccessLeft;
use crate::core::context::{CompletionsOfAWrite, GpuContext, TextureRegistration};
use crate::core::rhi::{
    PixelBuffer, PixelFormat, PixelPlanesWithinOneAllocation, RhiColorConverter, VulkanLayout,
};
use crate::core::{Error, Result};
use crate::vulkan::rhi::{
    COLOR_CONVERTER_WORKGROUP_SIZE, RhiCommandRecorder, VulkanAccess, VulkanStage,
    buffer_to_image_destination_pixel_format,
};

#[cfg(target_os = "macos")]
mod adopted_nv12_iosurface_conversion_recording;
mod rgba_texture_conversion_recording;
mod session_resolved_surfaces;
mod yuyv_pixel_buffer_conversion_recording;

/// Where a conversion source's pixels reach the GPU from.
enum SurfaceColorConversionSourcePixels {
    /// The allocation itself, imported into the device.
    ImportedPixelBuffer(PixelBuffer),
    /// A foreign device's DMA-BUF the device cannot import, mapped into this
    /// process and read by the GPU in place or through one staged copy.
    #[cfg(target_os = "linux")]
    ForeignDmaBufReadThroughAHostMapping {
        host_mapping_read_by_gpu: crate::vulkan::rhi::HostMappingReadByGpu,
        dma_buf_mapping: crate::linux::dma_buf_mapped_for_cpu_reads::DmaBufMappedForCpuReads,
    },
    /// An IOSurface's pages imported as a storage buffer, zero-copy.
    #[cfg(target_os = "macos")]
    ImportedIOSurface(crate::vulkan::rhi::ImportedIOSurfaceStorageBuffer),
}

/// Whether a conversion source is an RGBA or BGRA texture this session keeps.
enum RgbaOrBgraTextureSourceLookup {
    Kept,
    /// Read as a pixel buffer instead; a failed texture lookup's refusal is
    /// kept to name if that read fails too.
    NotATextureSource {
        texture_lookup_refusal: Option<Error>,
    },
}

/// A conversion source resolved once and read on every later conversion: its
/// pixels, what its registration says they are, and the layout the converter
/// reads them through.
struct SurfaceColorConversionSource {
    pixels: SurfaceColorConversionSourcePixels,
    pixel_format: PixelFormat,
    width: u32,
    height: u32,
    planes: PixelPlanesWithinOneAllocation,
}

/// An adopted NV12 IOSurface an RGBA texture converts into: its pages
/// imported as a storage buffer, and the format its registration states.
#[cfg(target_os = "macos")]
struct AdoptedNv12IOSurfaceConversionDestination {
    imported_iosurface: crate::vulkan::rhi::ImportedIOSurfaceStorageBuffer,
    pixel_format: PixelFormat,
    width: u32,
    height: u32,
}

/// One caller's conversions: the surface-share sources and YCbCr destinations
/// it has named, a converter per source or destination format, and the
/// recorder they dispatch on.
///
/// Owned by one helper's escalate registry, so the converters' staged bindings
/// are never shared with another node's conversions, and what a helper
/// resolved goes away with it.
#[derive(Default)]
pub(crate) struct SurfaceColorConversionSession {
    sources_by_surface_id: HashMap<String, SurfaceColorConversionSource>,
    /// Keyed by the source's pixel format and the destination texture's.
    color_converters_by_source_and_destination_format:
        HashMap<(PixelFormat, PixelFormat), RhiColorConverter>,
    rgba_or_bgra_texture_sources_by_surface_id: HashMap<String, TextureRegistration>,
    image_to_image_color_converters:
        Option<crate::vulkan::rhi::ImageToImageColorConvertersWithTheirKernelsBuilt>,
    yuyv_pixel_buffer_destinations_by_surface_id: HashMap<String, PixelBuffer>,
    rgba_to_yuyv_color_converter: Option<RhiColorConverter>,
    #[cfg(target_os = "macos")]
    nv12_iosurface_destinations_by_surface_id:
        HashMap<String, AdoptedNv12IOSurfaceConversionDestination>,
    #[cfg(target_os = "macos")]
    rgba_to_nv12_color_converters_by_destination_format: HashMap<PixelFormat, RhiColorConverter>,
    conversion_recorder: Option<RhiCommandRecorder>,
}

impl SurfaceColorConversionSession {
    /// Convert between `source_surface_id` and `destination_surface_id`,
    /// keeping the transfer curve, and return once the destination's next
    /// reader sees the result — with the texture registration whose layout
    /// the conversion settled, under the id it resolved under, for the caller
    /// to publish, and the value the conversion signaled on that texture's
    /// completion timeline where it wrote it. `ycbcr_side_color` describes whichever side is YCbCr: a
    /// YCbCr source converting into an RGBA texture, an RGBA texture
    /// converting into a YUYV pixel buffer, or on macOS an RGBA texture
    /// converting into an adopted NV12 IOSurface.
    pub(crate) fn convert_surface_into(
        &mut self,
        gpu: &GpuContext,
        source_surface_id: &str,
        destination_surface_id: &str,
        ycbcr_side_color: &H273ColorVui,
    ) -> Result<TextureSettledByAConversion> {
        gpu.refuse_a_retired_frame_id(source_surface_id)?;
        if self.converts_into_a_yuyv_pixel_buffer(gpu, source_surface_id, destination_surface_id)? {
            return self.convert_an_rgba_texture_into_a_yuyv_pixel_buffer(
                gpu,
                source_surface_id,
                destination_surface_id,
                ycbcr_side_color,
            );
        }
        #[cfg(target_os = "macos")]
        if self.converts_into_an_adopted_nv12_iosurface(
            gpu,
            source_surface_id,
            destination_surface_id,
        )? {
            return self.convert_an_rgba_texture_into_an_adopted_nv12_iosurface(
                gpu,
                source_surface_id,
                destination_surface_id,
                ycbcr_side_color,
            );
        }
        let texture_lookup_refusal =
            match self.rgba_or_bgra_texture_source_kept_for(gpu, source_surface_id) {
                RgbaOrBgraTextureSourceLookup::Kept => {
                    return self.convert_an_rgba_or_bgra_texture_into_an_rgba_texture(
                        gpu,
                        source_surface_id,
                        destination_surface_id,
                    );
                }
                RgbaOrBgraTextureSourceLookup::NotATextureSource {
                    texture_lookup_refusal,
                } => texture_lookup_refusal,
            };
        let source_color = ycbcr_side_color;
        let mut pooled_frame_source_of_this_conversion;
        let source =
            match pooled_frame_held_in_this_process(gpu, source_surface_id)? {
                Some(pooled_frame_source) => {
                    pooled_frame_source_of_this_conversion = pooled_frame_source;
                    &mut pooled_frame_source_of_this_conversion
                }
                None => {
                    if !self.sources_by_surface_id.contains_key(source_surface_id) {
                        let resolved = resolve_color_conversion_source_through_the_surface_store(
                        gpu,
                        source_surface_id,
                    )
                    .map_err(|pixel_buffer_refusal| match &texture_lookup_refusal {
                        Some(texture_lookup_refusal) => Error::GpuError(format!(
                            "surface {source_surface_id} resolves neither as a pixel buffer \
                             ({pixel_buffer_refusal}) nor as a texture ({texture_lookup_refusal})"
                        )),
                        None => pixel_buffer_refusal,
                    })?;
                        self.sources_by_surface_id
                            .insert(source_surface_id.to_string(), resolved);
                    }
                    self.sources_by_surface_id
                        .get_mut(source_surface_id)
                        .ok_or_else(|| {
                            Error::GpuError(format!(
                                "surface {source_surface_id} was resolved and is gone"
                            ))
                        })?
                }
            };
        let destination = resolve_color_conversion_destination(gpu, destination_surface_id)?;
        let destination_texture = destination.texture();
        if (destination_texture.width(), destination_texture.height())
            != (source.width, source.height)
        {
            return Err(Error::GpuError(format!(
                "surface {source_surface_id} is {}x{} and destination {destination_surface_id} \
                 is {}x{}; the conversion scales nothing",
                source.width,
                source.height,
                destination_texture.width(),
                destination_texture.height()
            )));
        }

        let source_layout = source
            .planes
            .color_converter_source_layout(source.pixel_format)?;
        let resolved_color = crate::core::color::ResolveH273ColorVuiDefaults::resolve_defaults(
            source_color,
            ColorSpaceKind::Yuv,
        );
        let destination_pixel_format =
            buffer_to_image_destination_pixel_format(destination_texture.format())?;
        let converter_key = (source.pixel_format, destination_pixel_format);
        let color_converter = match self
            .color_converters_by_source_and_destination_format
            .get(&converter_key)
        {
            Some(color_converter) => color_converter,
            None => self
                .color_converters_by_source_and_destination_format
                .entry(converter_key)
                .or_insert(
                    gpu.create_color_converter(source.pixel_format, destination_pixel_format)?,
                ),
        };
        let kernel = match &source.pixels {
            SurfaceColorConversionSourcePixels::ImportedPixelBuffer(pixel_buffer) => {
                color_converter.prepare_buffer_to_image(
                    pixel_buffer,
                    source_layout,
                    destination_texture,
                    &resolved_color,
                    resolved_color.transfer,
                )?
            }
            #[cfg(target_os = "linux")]
            SurfaceColorConversionSourcePixels::ForeignDmaBufReadThroughAHostMapping {
                host_mapping_read_by_gpu,
                ..
            } => color_converter.prepare_buffer_to_image(
                host_mapping_read_by_gpu.storage_buffer(),
                source_layout,
                destination_texture,
                &resolved_color,
                resolved_color.transfer,
            )?,
            #[cfg(target_os = "macos")]
            SurfaceColorConversionSourcePixels::ImportedIOSurface(imported_iosurface) => {
                color_converter.prepare_buffer_to_image(
                    imported_iosurface.storage_buffer(),
                    source_layout,
                    destination_texture,
                    &resolved_color,
                    resolved_color.transfer,
                )?
            }
        };
        #[cfg(target_os = "linux")]
        if let SurfaceColorConversionSourcePixels::ForeignDmaBufReadThroughAHostMapping {
            host_mapping_read_by_gpu,
            dma_buf_mapping,
        } = &mut source.pixels
        {
            dma_buf_mapping.begin_reads()?;
            host_mapping_read_by_gpu.stage_from_host();
        }
        #[cfg(target_os = "linux")]
        let _reads_through_the_dma_buf_mapping = match &source.pixels {
            SurfaceColorConversionSourcePixels::ForeignDmaBufReadThroughAHostMapping {
                dma_buf_mapping,
                ..
            } => Some(ReadsThroughADmaBufMappingThatEndOnDrop { dma_buf_mapping }),
            SurfaceColorConversionSourcePixels::ImportedPixelBuffer(_) => None,
        };

        let completions = record_and_submit_a_conversion(
            &mut self.conversion_recorder,
            gpu,
            &[&destination],
            &[],
            |recorder| {
                recorder.record_image_barrier(
                    destination_texture,
                    destination.current_layout(),
                    VulkanLayout::GENERAL,
                    VulkanStage::ALL_COMMANDS,
                    VulkanStage::COMPUTE_SHADER,
                    VulkanAccess::MEMORY_WRITE | VulkanAccess::MEMORY_READ,
                    VulkanAccess::SHADER_WRITE,
                )?;
                // A foreign writer's stores reach the GPU through no earlier
                // submission, so the read is made available from nothing; a buffer
                // the GPU or the CPU filled is ordered by the wide barrier every
                // read of an unknown producer takes.
                match &source.pixels {
                    SurfaceColorConversionSourcePixels::ImportedPixelBuffer(pixel_buffer) => {
                        if source.planes.written_by_a_foreign_device() {
                            recorder.record_buffer_barrier(
                                pixel_buffer,
                                VulkanStage::NONE,
                                VulkanStage::COMPUTE_SHADER,
                                VulkanAccess::NONE,
                                VulkanAccess::SHADER_READ,
                            )?;
                        } else {
                            recorder.record_buffer_barrier(
                                pixel_buffer,
                                VulkanStage::ALL_COMMANDS,
                                VulkanStage::COMPUTE_SHADER,
                                VulkanAccess::MEMORY_WRITE,
                                VulkanAccess::SHADER_READ,
                            )?;
                        }
                    }
                    #[cfg(target_os = "linux")]
                    SurfaceColorConversionSourcePixels::ForeignDmaBufReadThroughAHostMapping {
                        host_mapping_read_by_gpu,
                        ..
                    } => {
                        recorder.record_buffer_barrier(
                            host_mapping_read_by_gpu.storage_buffer(),
                            VulkanStage::HOST,
                            VulkanStage::COMPUTE_SHADER,
                            VulkanAccess::HOST_WRITE,
                            VulkanAccess::SHADER_READ,
                        )?;
                    }
                    #[cfg(target_os = "macos")]
                    SurfaceColorConversionSourcePixels::ImportedIOSurface(imported_iosurface) => {
                        recorder.record_buffer_barrier(
                            imported_iosurface.storage_buffer(),
                            VulkanStage::NONE,
                            VulkanStage::COMPUTE_SHADER,
                            VulkanAccess::NONE,
                            VulkanAccess::SHADER_READ,
                        )?;
                    }
                }
                recorder.record_dispatch(
                    &kernel,
                    source.width.div_ceil(COLOR_CONVERTER_WORKGROUP_SIZE),
                    source.height.div_ceil(COLOR_CONVERTER_WORKGROUP_SIZE),
                    1,
                )?;
                recorder.record_image_barrier(
                    destination_texture,
                    VulkanLayout::GENERAL,
                    VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
                    VulkanStage::COMPUTE_SHADER,
                    VulkanStage::ALL_COMMANDS,
                    VulkanAccess::SHADER_WRITE,
                    VulkanAccess::MEMORY_READ,
                )
            },
            || {
                destination.note_the_access_a_write_left(
                    TextureAccessLeft::visible_to_every_later_command(
                        VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
                    ),
                )
            },
        )?;
        Ok(TextureSettledByAConversion::written(
            destination_surface_id,
            destination,
            &completions,
        ))
    }
}

/// The texture whose layout a conversion settled, under the id it resolved
/// under, and the value the conversion signaled on its completion timeline
/// where it wrote the texture and the texture carries one.
pub(crate) struct TextureSettledByAConversion {
    pub(crate) surface_id: String,
    pub(crate) registration: TextureRegistration,
    pub(crate) completion_value: Option<u64>,
}

impl TextureSettledByAConversion {
    /// The texture a conversion wrote, and the value `completions` names for it.
    fn written(
        surface_id: &str,
        registration: TextureRegistration,
        completions: &CompletionsOfAWrite,
    ) -> Self {
        let completion_value = completions.completion_value_signaled_for(&registration);
        Self {
            surface_id: surface_id.to_string(),
            registration,
            completion_value,
        }
    }

    /// The texture a conversion only read, whose layout it settled.
    fn read(surface_id: &str, registration: TextureRegistration) -> Self {
        Self {
            surface_id: surface_id.to_string(),
            registration,
            completion_value: None,
        }
    }
}

/// Begin the session's conversion recorder, built on first use, and record
/// into it with `record`, then submit it as a write of each texture of
/// `written` reading each of `read`, under the lock every batch of passes submits under, signaling the
/// completion timeline each carries; `publish_the_layouts_it_leaves` updates the
/// layout of each texture the conversion transitions before its values are
/// recorded. Answers once the conversion has completed, so a reader of what it
/// wrote or read after it sees it done. A conversion refused anywhere after
/// the recorder began abandons its recording, so the next one begins clean.
fn record_and_submit_a_conversion(
    conversion_recorder: &mut Option<RhiCommandRecorder>,
    gpu: &GpuContext,
    written: &[&TextureRegistration],
    read: &[&TextureRegistration],
    record: impl FnOnce(&mut RhiCommandRecorder) -> Result<()>,
    publish_the_layouts_it_leaves: impl FnOnce(),
) -> Result<CompletionsOfAWrite> {
    let recorder = match conversion_recorder.as_mut() {
        Some(recorder) => recorder,
        None => {
            conversion_recorder.insert(gpu.create_command_recorder("surface_color_conversion")?)
        }
    };
    // Begun before the lock every batch submits under is taken: beginning
    // waits for the recorder's previous submission.
    recorder.begin()?;
    let ((), completions) = gpu
        .submit_a_write_of_registered_textures(
            written,
            &read
                .iter()
                .filter_map(|registration| registration.completion_timeline())
                .collect::<Vec<_>>(),
            |wait_and_signals| {
                record(recorder)?;
                recorder
                    .host_inner_mut()
                    .submit_waiting_and_signaling_timelines(
                        wait_and_signals.wait,
                        wait_and_signals.signals,
                    )
            },
            |()| publish_the_layouts_it_leaves(),
        )
        .inspect_err(|_| recorder.abort_recording())?;
    recorder.wait_for_completion()?;
    Ok(completions)
}

/// Whether `surface_id` names a pooled YCbCr frame in this process, which
/// converts into an RGBA texture and never out of one.
fn a_pooled_ycbcr_frame_held_in_this_process(gpu: &GpuContext, surface_id: &str) -> bool {
    crate::core::rhi::PublishedPixelBufferFrameId::parse(surface_id).is_some()
        && gpu
            .pooled_backing_held_in_this_process(surface_id)
            .is_some_and(|pixel_buffer| {
                matches!(
                    pixel_buffer.format(),
                    PixelFormat::Nv12VideoRange
                        | PixelFormat::Nv12FullRange
                        | PixelFormat::P010VideoRange
                        | PixelFormat::P010FullRange
                        | PixelFormat::Yuyv422
                        | PixelFormat::Uyvy422
                )
            })
}

/// The pooled frame `surface_id` names in this process, with its format,
/// extent and tight layout — resolved per conversion, since a frame id names
/// one generation of a slot the pool hands back once it is read.
fn pooled_frame_held_in_this_process(
    gpu: &GpuContext,
    surface_id: &str,
) -> Result<Option<SurfaceColorConversionSource>> {
    if crate::core::rhi::PublishedPixelBufferFrameId::parse(surface_id).is_none() {
        return Ok(None);
    }
    if let Some(pixel_buffer) = gpu.pooled_backing_held_in_this_process(surface_id)
        && pixel_buffer.width != 0
    {
        let pixel_format = pixel_buffer.format();
        let (width, height) = (pixel_buffer.width, pixel_buffer.height);
        let tight = PixelPlanesWithinOneAllocation::tightly_packed(pixel_format, width, height)?;
        let planes = PixelPlanesWithinOneAllocation::new(
            pixel_format,
            width,
            height,
            pixel_buffer.plane_size(0),
            tight.plane_offsets_bytes().to_vec(),
            tight.plane_strides_bytes().to_vec(),
            false,
        )?;
        return Ok(Some(SurfaceColorConversionSource {
            pixels: SurfaceColorConversionSourcePixels::ImportedPixelBuffer(pixel_buffer),
            pixel_format,
            width,
            height,
            planes,
        }));
    }
    Ok(None)
}

/// The surface-share registration's pixels: imported into the device, or —
/// for a foreign device's DMA-BUF the device cannot import — mapped into this
/// process and read by the GPU through that mapping.
#[cfg(target_os = "linux")]
fn resolve_color_conversion_source_through_the_surface_store(
    gpu: &GpuContext,
    surface_id: &str,
) -> Result<SurfaceColorConversionSource> {
    let store = gpu.surface_store().ok_or_else(|| {
        Error::Configuration(format!(
            "surface {surface_id} is not a pixel buffer this process holds, and no surface-share \
             service is connected to look it up"
        ))
    })?;
    if !gpu.gpu_capabilities().supports_cross_device_dma_buf_probe
        && let Ok(registration) = store.lookup_dma_buf_registration_without_importing_it(surface_id)
        && registration.planes.written_by_a_foreign_device()
    {
        return foreign_dma_buf_read_through_a_host_mapping(
            gpu,
            surface_id,
            registration,
            WhyAForeignDmaBufIsReadThroughAHostMapping::TheDriverIsBlocklistedForCrossDeviceDmaBufImports,
        );
    }
    match store.lookup_pixel_buffer_with_its_plane_layout(surface_id) {
        Ok(looked_up) => Ok(SurfaceColorConversionSource {
            pixels: SurfaceColorConversionSourcePixels::ImportedPixelBuffer(looked_up.pixel_buffer),
            pixel_format: looked_up.pixel_format,
            width: looked_up.width,
            height: looked_up.height,
            planes: looked_up.planes,
        }),
        Err(import_failure) => {
            match store.lookup_dma_buf_registration_without_importing_it(surface_id) {
                Ok(registration) if registration.planes.written_by_a_foreign_device() => {
                    foreign_dma_buf_read_through_a_host_mapping(
                        gpu,
                        surface_id,
                        registration,
                        WhyAForeignDmaBufIsReadThroughAHostMapping::TheDmaBufImportFailed(
                            import_failure.to_string(),
                        ),
                    )
                }
                _ => Err(import_failure),
            }
        }
    }
}

/// Why a foreign device's DMA-BUF reaches the converter through a host
/// mapping instead of a Vulkan import of the buffer.
#[cfg(target_os = "linux")]
enum WhyAForeignDmaBufIsReadThroughAHostMapping {
    /// The device is never asked to import the DMA-BUF, nor its mapping as a
    /// host pointer: NVIDIA refuses that import with
    /// `ERROR_OUT_OF_DEVICE_MEMORY` and then fails every later allocation.
    TheDriverIsBlocklistedForCrossDeviceDmaBufImports,
    /// The device refused the DMA-BUF import with this error; its mapping may
    /// still import as a host pointer.
    TheDmaBufImportFailed(String),
}

/// Map a foreign device's DMA-BUF `registration` read-only and hand the
/// mapping to GPU reads, logging once why the buffer itself was not
/// imported and which tier the mapping took.
#[cfg(target_os = "linux")]
fn foreign_dma_buf_read_through_a_host_mapping(
    gpu: &GpuContext,
    surface_id: &str,
    registration: crate::core::context::surfaces_and_their_stores::surface_store::DmaBufRegistrationWithItsPlaneLayout,
    why_the_dma_buf_is_not_imported: WhyAForeignDmaBufIsReadThroughAHostMapping,
) -> Result<SurfaceColorConversionSource> {
    use crate::linux::dma_buf_mapped_for_cpu_reads::DmaBufMappedForCpuReads;
    let dma_buf_mapping =
        DmaBufMappedForCpuReads::map(registration.dma_buf_fd, registration.allocation_byte_size)?;
    // SAFETY: the mapping moves into the source beside the host mapping and
    // is dropped after it, so it outlives every read the host mapping serves.
    let (host_mapping_read_by_gpu, why_the_dma_buf_is_not_imported) =
        match why_the_dma_buf_is_not_imported {
            WhyAForeignDmaBufIsReadThroughAHostMapping::TheDriverIsBlocklistedForCrossDeviceDmaBufImports => {
                let why = "this device's driver is blocklisted for cross-device DMA-BUF imports";
                let staged = unsafe {
                    gpu.stage_host_mapping_for_gpu_reads(
                        dma_buf_mapping.mapped_ptr(),
                        dma_buf_mapping.allocation_byte_size(),
                        format!("{why}, so its mapping is not imported as a host pointer either"),
                    )
                }?;
                (staged, why.to_string())
            }
            WhyAForeignDmaBufIsReadThroughAHostMapping::TheDmaBufImportFailed(import_failure) => {
                let imported_or_staged = unsafe {
                    gpu.import_host_mapping_for_gpu_reads(
                        dma_buf_mapping.mapped_ptr(),
                        dma_buf_mapping.mapped_byte_len(),
                        dma_buf_mapping.allocation_byte_size(),
                    )
                }?;
                (imported_or_staged, import_failure)
            }
        };
    tracing::info!(
        surface_id,
        tier = host_mapping_read_by_gpu.tier().as_str(),
        why_the_dma_buf_is_not_imported,
        host_pointer_import_refusal = ?host_mapping_read_by_gpu.fallback_reason(),
        "a foreign device's DMA-BUF reaches the color converter through a host mapping"
    );
    Ok(SurfaceColorConversionSource {
        pixels: SurfaceColorConversionSourcePixels::ForeignDmaBufReadThroughAHostMapping {
            host_mapping_read_by_gpu,
            dma_buf_mapping,
        },
        pixel_format: registration.pixel_format,
        width: registration.width,
        height: registration.height,
        planes: registration.planes,
    })
}

/// One conversion's read of a DMA-BUF through its mapping, already begun
/// with the exporter's read sync, and ended when this drops — after the
/// conversion was waited for, or on the path that abandoned it.
#[cfg(target_os = "linux")]
struct ReadsThroughADmaBufMappingThatEndOnDrop<'mapping> {
    dma_buf_mapping: &'mapping crate::linux::dma_buf_mapped_for_cpu_reads::DmaBufMappedForCpuReads,
}

#[cfg(target_os = "linux")]
impl Drop for ReadsThroughADmaBufMappingThatEndOnDrop<'_> {
    fn drop(&mut self) {
        if let Err(sync_failure) = self.dma_buf_mapping.end_reads() {
            tracing::warn!("ending a read through a DMA-BUF mapping failed: {sync_failure}");
        }
    }
}

/// Refused by name: no surface-share service runs here to look a surface up in.
#[cfg(target_os = "windows")]
fn resolve_color_conversion_source_through_the_surface_store(
    _gpu: &GpuContext,
    surface_id: &str,
) -> Result<SurfaceColorConversionSource> {
    Err(Error::NotSupported(format!(
        "surface {surface_id} is not a pixel buffer this process holds, and reading another \
         process's surface is not supported on Windows yet"
    )))
}

/// The surface-share registration's IOSurface, its pages imported as a
/// storage buffer, with its planes where the surface itself lays them out.
#[cfg(target_os = "macos")]
fn resolve_color_conversion_source_through_the_surface_store(
    gpu: &GpuContext,
    surface_id: &str,
) -> Result<SurfaceColorConversionSource> {
    let store = gpu.surface_store().ok_or_else(|| {
        Error::Configuration(format!(
            "surface {surface_id} is not a pixel buffer this process holds, and no surface-share \
             service is connected to look it up"
        ))
    })?;
    let registration = store.lookup_iosurface_registration_without_importing_it(surface_id)?;
    let planes = iosurface_planes_within_its_allocation(
        &registration.iosurface,
        registration.pixel_format,
        registration.width,
        registration.height,
    )?;
    let imported_iosurface = gpu.import_iosurface_as_storage_buffer(&registration.iosurface)?;
    Ok(SurfaceColorConversionSource {
        pixels: SurfaceColorConversionSourcePixels::ImportedIOSurface(imported_iosurface),
        pixel_format: registration.pixel_format,
        width: registration.width,
        height: registration.height,
        planes,
    })
}

/// Where `iosurface`'s planes sit from its base address, at its own strides;
/// a surface another device fills, so its reads take no prior GPU write.
#[cfg(target_os = "macos")]
fn iosurface_planes_within_its_allocation(
    iosurface: &objc2_io_surface::IOSurfaceRef,
    pixel_format: PixelFormat,
    width: u32,
    height: u32,
) -> Result<PixelPlanesWithinOneAllocation> {
    let base_address = iosurface.base_address().as_ptr() as u64;
    let (plane_offsets_bytes, plane_strides_bytes) = if iosurface.plane_count() == 0 {
        (vec![0], vec![iosurface.bytes_per_row() as u64])
    } else {
        (0..iosurface.plane_count())
            .map(|plane_index| {
                (
                    (iosurface.base_address_of_plane(plane_index).as_ptr() as u64)
                        .saturating_sub(base_address),
                    iosurface.bytes_per_row_of_plane(plane_index) as u64,
                )
            })
            .unzip()
    };
    PixelPlanesWithinOneAllocation::new(
        pixel_format,
        width,
        height,
        iosurface.alloc_size() as u64,
        plane_offsets_bytes,
        plane_strides_bytes,
        true,
    )
}

/// The texture `surface_id` names, refused unless the converter can write it:
/// an `rgba8_unorm` or `rgba16_float` texture allocated with `storage_binding`
/// usage.
fn resolve_color_conversion_destination(
    gpu: &GpuContext,
    surface_id: &str,
) -> Result<TextureRegistration> {
    gpu.refuse_a_retired_frame_id(surface_id)?;
    let registration = gpu.resolve_texture_registration_by_surface_id(surface_id, None, 0, 0)?;
    let texture = registration.texture();
    buffer_to_image_destination_pixel_format(texture.format())
        .map_err(|refusal| Error::GpuError(format!("surface {surface_id}: {refusal}")))?;
    if !texture.supports_storage_write() {
        return Err(Error::GpuError(format!(
            "surface {surface_id}'s texture was allocated without \"storage_binding\" usage, so \
             the conversion cannot write it"
        )));
    }
    Ok(registration)
}
