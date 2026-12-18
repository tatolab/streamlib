// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Public encoder API for the codec layer.
//!
//! [`SimpleEncoder`] wraps the internal encoder pipeline (video session,
//! DPB, command buffers, query pool) and exposes `submit_frame` /
//! `encode_image` methods for callers who want encoded bitstream output
//! from either raw NV12 pixels or GPU-resident RGBA images.

pub mod config;
mod encode_frame_reference_planning;
mod encodes_in_flight;
mod gop;
mod session;
mod session_parameters;
mod staging;
mod submit;
mod vui_patch;

#[cfg(test)]
mod encode_slot_ring_tests;
#[cfg(test)]
mod encodes_in_flight_tests;
#[cfg(test)]
mod tests;

pub use config::{
    Codec, EncodePacket, EncodedOutput, FrameType, Preset, RateControlMode, SimpleEncoderConfig,
    default_effort_level,
};
pub(crate) use encodes_in_flight::TimelineValueOnTheGpu;
pub use encodes_in_flight::{
    ENCODES_IN_FLIGHT, EncodeFinished, EncodeSubmission, LONGEST_AN_ENCODE_IS_WAITED_FOR,
};
pub use session_parameters::SPS_VUI_CHROMA_SAMPLE_LOC_TYPE;

use std::ptr;
use std::sync::Arc;
use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;
use vulkanalia_vma as vma;

use streamlib_consumer_rhi::{SampledImageReadLayout, VulkanLayout};

use crate::vk_video_encoder::vk_encoder_config_h264::EncoderConfigH264;
use crate::vk_video_encoder::vk_encoder_config_h265::EncoderConfigH265;
use crate::vk_video_encoder::vk_video_encoder_h264::VkVideoEncoderH264;
use crate::vk_video_encoder::vk_video_encoder_h265::VkVideoEncoderH265;
use crate::vk_video_encoder::vk_video_gop_structure::{GopState, VkVideoGopStructure};
use crate::{VideoError, VulkanVideoCodecDevice, VulkanVideoEncodeContext};

use config::{DpbSlot, EncodeConfig};
use gop::ReorderEntry;

// ===========================================================================
// SimpleEncoder
// ===========================================================================
//
// High-level encoder that owns the complete Vulkan encode pipeline: instance,
// device, video session, DPB, bitstream buffer, staging, source image, and
// GOP-driven frame type selection. Callers encode raw NV12 frames or
// GPU-resident RGBA images.

/// High-level encoder that handles all Vulkan boilerplate automatically.
///
/// Owns the complete Vulkan Video encode pipeline including video session,
/// DPB, bitstream buffer, staging buffer, source image, and GOP-driven
/// frame type selection.
pub struct SimpleEncoder {
    pub(crate) device: vulkanalia::Device,

    // --- Encoder fields (merged from former Encoder struct) ---
    pub(crate) ctx: Arc<VulkanVideoEncodeContext>,
    pub(crate) codec_flag: vk::VideoCodecOperationFlagsKHR,

    // Configuration (set during configure())
    pub(crate) encode_config: Option<EncodeConfig>,

    // Vulkan Video session — Arc owns the `VkVideoSessionKHR` + its bound
    // VMA allocations; the raw shadow handle is for hot-path codec
    // command recording. The Arc is dropped in the Drop impl AFTER
    // session_params_arc so the parameters destructor runs first
    // (Vulkan spec requires parameters to outlive the session they
    // parent under).
    pub(crate) video_session: vk::VideoSessionKHR,
    pub(crate) video_session_arc: Option<Arc<crate::VulkanVideoSession>>,
    pub(crate) session_params: vk::VideoSessionParametersKHR,
    pub(crate) session_params_arc: Option<Arc<crate::VulkanVideoSessionParameters>>,

    // DPB images (library-managed, device-local).
    //
    // Exactly one of `dpb_texture` (shared-array-layered shape, one VkImage
    // with N layers) or `dpb_separate_textures` (N separate VkImages, one
    // per slot — used when the driver advertises SEPARATE_REFERENCE_IMAGES)
    // is populated per session, depending on the driver capabilities.
    pub(crate) dpb_texture: Option<crate::VulkanVideoDpbImage>,
    pub(crate) dpb_separate_textures: Vec<crate::VulkanVideoDpbImage>,
    pub(crate) dpb_slots: Vec<DpbSlot>,

    // Command recording: the pool every encode slot's command buffer is
    // allocated from.
    pub(crate) command_pool: vk::CommandPool,

    // Query pool for encode feedback (offset + size), one query per encode
    // slot. Owned via the engine RHI primitive — `VulkanQueryPool::Drop`
    // runs `vkDestroyQueryPool` so the encoder's teardown path doesn't
    // touch it directly. `None` before `configure()` populates it.
    pub(crate) query_pool: Option<crate::VulkanQueryPool>,

    // The ring each frame encodes through and the frames on the GPU; `None`
    // before `configure()` populates it.
    pub(crate) encodes_in_flight: Option<encodes_in_flight::EncodesInFlight>,
    // Frames read back before anyone asked for them — while a submit waited
    // for a slot, or before what they read was let go of — handed out with
    // the next frames taken.
    pub(crate) finished_and_not_yet_taken: Vec<EncodeFinished>,
    pub(crate) submissions_handed: u64,

    // Frame counters
    pub(crate) frame_count: u64,
    pub(crate) encode_order_count: u64,
    /// POC counter that resets on IDR frames (H.265 requirement).
    pub(crate) poc_counter: u64,

    // Whether the GPU has run the session's reset and rate control
    pub(crate) session_initialized: bool,

    // Aligned width/height from driver capabilities
    pub(crate) aligned_width: u32,
    pub(crate) aligned_height: u32,

    // Track whether the session has been configured
    pub(crate) configured: bool,

    // Effective quality level (clamped to driver's max_quality_levels - 1)
    pub(crate) effective_quality_level: u32,

    // --- H.265-specific encoder ---
    pub(crate) h265_encoder: Option<Box<VkVideoEncoderH265>>,
    pub(crate) h265_config: Option<EncoderConfigH265>,

    // --- H.264-specific encoder ---
    pub(crate) h264_encoder: Option<Box<VkVideoEncoderH264>>,
    pub(crate) h264_config: Option<EncoderConfigH264>,

    // --- SimpleEncoder's own fields ---

    // Source image + staging buffer (reused across frames)
    pub(crate) source_image: vk::Image,
    pub(crate) source_view: vk::ImageView,
    pub(crate) source_allocation: vma::Allocation,
    pub(crate) staging_buffer: vk::Buffer,
    pub(crate) staging_allocation: vma::Allocation,
    pub(crate) staging_mapped_ptr: *mut u8,
    pub(crate) staging_size: usize,

    // Transfer command pool/buffer (for staging uploads + layout transitions)
    pub(crate) transfer_pool: vk::CommandPool,
    pub(crate) transfer_cb: vk::CommandBuffer,
    pub(crate) transfer_fence: vk::Fence,
    pub(crate) transfer_queue: vk::Queue,
    pub(crate) transfer_queue_family: u32,

    // Encode queue (may differ from transfer queue)
    pub(crate) encode_queue: vk::Queue,
    pub(crate) encode_queue_family: u32,

    // Compute queue for RGB→NV12 conversion
    pub(crate) compute_queue: vk::Queue,
    pub(crate) compute_queue_family: u32,

    // Lazy-initialized RGB→NV12 converter
    pub(crate) rgb_to_nv12: Option<crate::rgb_to_nv12::RgbToNv12Converter>,

    // GOP structure + state
    pub(crate) gop: VkVideoGopStructure,
    pub(crate) gop_state: GopState,
    pub(crate) frame_counter: u64,
    pub(crate) force_idr_flag: bool,

    // B-frame reorder buffer
    pub(crate) reorder_buffer: Vec<ReorderEntry>,

    // Cached header bytes (SPS/PPS or VPS/SPS/PPS)
    pub(crate) cached_header: Vec<u8>,

    // Config
    pub(crate) config: SimpleEncoderConfig,
    pub(crate) prepend_header: bool,

    // The device every submit and allocation rides through.
    pub(crate) codec_device: Arc<dyn VulkanVideoCodecDevice>,
}

// SAFETY: Vulkan handles are only accessed through &mut self methods.
// The raw pointers (staging_mapped_ptr, bitstream_mapped_ptr) are only
unsafe impl Send for SimpleEncoder {}

impl SimpleEncoder {
    /// Create a `SimpleEncoder` on `codec_device`, encoding on its video encode
    /// queue, converting on its compute queue and staging on its transfer queue.
    ///
    /// # Errors
    ///
    /// Returns an error if the config is invalid, the device enabled no Vulkan
    /// Video encode queue, or any Vulkan resource creation fails.
    pub fn new(
        codec_device: Arc<dyn VulkanVideoCodecDevice>,
        config: SimpleEncoderConfig,
    ) -> Result<Self, VideoError> {
        config.validate().map_err(VideoError::BitstreamError)?;
        let encode_queue = codec_device.video_encode_queue().ok_or_else(|| {
            VideoError::BitstreamError(
                "device has no video encode queue family — \
                 GPU does not support Vulkan Video encode"
                    .into(),
            )
        })?;
        let transfer_queue = codec_device.transfer_queue();
        let compute_queue = codec_device.compute_queue();
        unsafe {
            Self::create_on_codec_device(
                config,
                codec_device,
                encode_queue,
                transfer_queue,
                compute_queue,
            )
        }
    }

    /// Returns the cached SPS/PPS (H.264) or VPS/SPS/PPS (H.265) header
    /// bytes.  These should be written at the start of a file or sent before
    /// the first IDR in a live stream.
    pub fn header(&self) -> &[u8] {
        &self.cached_header
    }

    /// Force the next frame to be encoded as an IDR keyframe.
    ///
    /// Useful for live streaming when a new viewer connects and needs a
    /// clean decode entry point.
    pub fn force_idr(&mut self) {
        self.force_idr_flag = true;
    }

    // -- Device / queue / allocator accessors ---------------------------------
    //
    // These let callers (e.g. streamlib) create VkImages on the **same** device
    // so the image views can be passed to `encode_image()`.

    /// Returns a reference to the Vulkan device used by this encoder.
    pub fn device(&self) -> &vulkanalia::Device {
        &self.device
    }

    /// Returns the physical device selected during encoder construction.
    pub fn physical_device(&self) -> vk::PhysicalDevice {
        self.ctx.physical_device()
    }

    /// Returns a shared reference to the VMA allocator used by this encoder.
    pub fn allocator(&self) -> &Arc<vma::Allocator> {
        self.ctx.allocator()
    }

    /// Returns the transfer queue family index and queue handle.
    ///
    /// Callers can use these to upload RGBA pixels into a VkImage before
    /// passing its view to [`encode_image`](Self::encode_image).
    pub fn transfer_queue(&self) -> (u32, vk::Queue) {
        (self.transfer_queue_family, self.transfer_queue)
    }

    /// Returns the compute queue family index and queue handle.
    pub fn compute_queue(&self) -> (u32, vk::Queue) {
        (self.compute_queue_family, self.compute_queue)
    }

    /// Returns the aligned width and height used by the encode session —
    /// the coded extent the bitstream carries before its conformance crop.
    ///
    /// The driver may round up from the config width/height to satisfy
    /// codec alignment requirements. An RGBA source passed to
    /// [`encode_image`](Self::encode_image) only has to cover the
    /// configured picture area; the gap up to this extent encodes as
    /// edge-replicated padding the conformance crop hides.
    pub fn aligned_extent(&self) -> (u32, u32) {
        (self.aligned_width, self.aligned_height)
    }

    /// Submit a raw NV12 frame for encoding.
    ///
    /// The `nv12_data` slice must contain exactly `width * height * 3 / 2`
    /// bytes in NV12 format (Y plane followed by interleaved UV plane).
    ///
    /// The encoder automatically selects the frame type (IDR, I, P) via the
    /// GOP structure.  Use [`force_idr`](Self::force_idr) to override.
    ///
    /// Returns an [`EncodePacket`] with the encoded bitstream data.  On the
    /// first IDR (or every IDR if `prepend_header_to_idr` is set), the
    /// SPS/PPS header is prepended to the data.
    pub fn submit_frame(
        &mut self,
        nv12_data: &[u8],
        timestamp_ns: Option<i64>,
    ) -> Result<Vec<EncodePacket>, VideoError> {
        let expected_size = (self.config.width * self.config.height * 3 / 2) as usize;
        if nv12_data.len() < expected_size {
            return Err(VideoError::BitstreamError(format!(
                "NV12 data too small: expected {} bytes, got {}",
                expected_size,
                nv12_data.len()
            )));
        }

        unsafe { self.submit_frame_reordered(nv12_data, timestamp_ns) }
    }

    /// Encode a GPU-resident RGBA image directly, without CPU staging, and
    /// return its packet together with any frame handed before it that was
    /// still in flight.
    ///
    /// Runs the RGB→NV12 compute shader on the GPU, then feeds the NV12
    /// result to the video encoder. The input image must already be in
    /// `rgba_image_layout`.
    ///
    /// The `RgbToNv12Converter` is lazily created on first call and reused
    /// for subsequent frames.
    ///
    /// `source_width` / `source_height` are the real extent of the image
    /// behind the view. A source covering the configured picture area but
    /// smaller than the codec-aligned extent is legal: the converter
    /// edge-replicates into the alignment padding the SPS conformance crop
    /// hides. A source smaller than the configured picture area is refused
    /// naming both extents — encoding it would smear its edge pixels across
    /// the missing picture region.
    pub fn encode_image(
        &mut self,
        rgba_image_view: vk::ImageView,
        rgba_image_layout: SampledImageReadLayout,
        source_width: u32,
        source_height: u32,
        timestamp_ns: Option<i64>,
    ) -> Result<Vec<EncodePacket>, VideoError> {
        self.submit_image(
            rgba_image_view,
            rgba_image_layout,
            source_width,
            source_height,
            timestamp_ns,
        )?;
        self.every_packet_once_every_encode_in_flight_finished()
    }

    /// Hand a GPU-resident RGBA image to the encoder, as
    /// [`encode_image`](Self::encode_image) encodes it, and return once its
    /// conversion and encode are submitted. Its packet is read back by
    /// [`take_the_finished_encodes`](Self::take_the_finished_encodes) or
    /// [`wait_for_every_encode_in_flight`](Self::wait_for_every_encode_in_flight)
    /// once the GPU has encoded it; the image is read until then.
    pub fn submit_image(
        &mut self,
        rgba_image_view: vk::ImageView,
        rgba_image_layout: SampledImageReadLayout,
        source_width: u32,
        source_height: u32,
        timestamp_ns: Option<i64>,
    ) -> Result<EncodeSubmission, VideoError> {
        self.refuse_a_source_short_of_the_configured_picture_area(
            "submit_image",
            source_width,
            source_height,
        )?;
        unsafe {
            self.submit_rgba_source(
                &crate::rgb_to_nv12::RgbaSourceOfAConversion {
                    rgba_image_view,
                    rgba_image_layout,
                    rgba_source_barrier: None,
                    source_width,
                    source_height,
                    producers_write: None,
                    owned_by_another_process: None,
                },
                timestamp_ns,
            )
        }
    }

    /// Encode an RGBA image published in `published_layout`, returning the
    /// packets — its own and any frame handed before it still in flight —
    /// and the layout the image is left in.
    ///
    /// The image is sampled in the layout it was published in when a sampled
    /// image may be read in it, and is otherwise barriered into
    /// `SHADER_READ_ONLY_OPTIMAL` first; an image published in `UNDEFINED` is
    /// refused. The source extent is bound by the same picture-area rule as
    /// [`encode_image`](Self::encode_image). The caller republishes the
    /// returned layout wherever it records the image's layout.
    pub fn encode_rgba_image_published_in(
        &mut self,
        rgba_image: vk::Image,
        rgba_image_view: vk::ImageView,
        published_layout: VulkanLayout,
        source_width: u32,
        source_height: u32,
        timestamp_ns: Option<i64>,
    ) -> Result<(Vec<EncodePacket>, VulkanLayout), VideoError> {
        self.refuse_a_source_short_of_the_configured_picture_area(
            "encode_rgba_image_published_in",
            source_width,
            source_height,
        )?;
        let (rgba_image_layout, rgba_source_barrier) = the_sampled_layout_of_a_source_published_in(
            "encode_rgba_image_published_in",
            rgba_image,
            published_layout,
        )?;
        unsafe {
            self.submit_rgba_source(
                &crate::rgb_to_nv12::RgbaSourceOfAConversion {
                    rgba_image_view,
                    rgba_image_layout,
                    rgba_source_barrier,
                    source_width,
                    source_height,
                    producers_write: None,
                    owned_by_another_process: None,
                },
                timestamp_ns,
            )
        }?;
        let packets = self.every_packet_once_every_encode_in_flight_finished()?;
        Ok((packets, rgba_image_layout.into()))
    }

    /// Hand the encoder a texture another process wrote, and return once its
    /// conversion and encode are submitted, with the layout the texture is
    /// left in: nothing waits on the CPU for the producer's write, which the
    /// conversion waits for on the GPU, or for the encode, read back once it
    /// completes as [`take_the_finished_encodes`](Self::take_the_finished_encodes)
    /// reads it.
    ///
    /// The conversion acquires the texture from the producer's queue family
    /// in the layout it was published in and releases it back once it has
    /// read it, sampling it as
    /// [`encode_rgba_image_published_in`](Self::encode_rgba_image_published_in)
    /// samples an image. The texture stays the producer's to reuse only once
    /// the frame is read back; the caller republishes the returned layout
    /// then.
    pub fn submit_rgba_texture_produced_in_another_process(
        &mut self,
        produced: crate::rgb_to_nv12::RgbaTextureProducedInAnotherProcess<'_>,
        timestamp_ns: Option<i64>,
    ) -> Result<(EncodeSubmission, VulkanLayout), VideoError> {
        let texture = produced.texture;
        self.refuse_a_source_short_of_the_configured_picture_area(
            "submit_rgba_texture_produced_in_another_process",
            texture.width(),
            texture.height(),
        )?;
        let (rgba_image_layout, rgba_source_barrier) = the_sampled_layout_of_a_source_published_in(
            "submit_rgba_texture_produced_in_another_process",
            texture.image(),
            produced.published_layout,
        )?;
        let rgba_image_view = texture.image_view()?;
        let (producers_write, owned_by_another_process) =
            produced.the_write_to_wait_for_and_the_ownership()?;
        let submission = unsafe {
            self.submit_rgba_source(
                &crate::rgb_to_nv12::RgbaSourceOfAConversion {
                    rgba_image_view,
                    rgba_image_layout,
                    rgba_source_barrier,
                    source_width: texture.width(),
                    source_height: texture.height(),
                    producers_write,
                    owned_by_another_process: Some(owned_by_another_process),
                },
                timestamp_ns,
            )
        }?;
        Ok((submission, rgba_image_layout.into()))
    }

    /// A source smaller than the configured picture area is refused naming
    /// both extents — encoding it would smear its edge pixels across the
    /// missing picture region.
    fn refuse_a_source_short_of_the_configured_picture_area(
        &self,
        refusing_entry_point: &str,
        source_width: u32,
        source_height: u32,
    ) -> Result<(), VideoError> {
        if source_width < self.config.width || source_height < self.config.height {
            return Err(VideoError::BitstreamError(format!(
                "{refusing_entry_point}: source {}x{} does not cover the session's configured \
                 picture area {}x{}",
                source_width, source_height, self.config.width, self.config.height
            )));
        }
        Ok(())
    }

    /// Eagerly allocate the GPU resources used by [`encode_image`](Self::encode_image).
    ///
    /// Creates the RGB→NV12 converter (an NV12 VkImage, per-plane views, compute
    /// pipeline, command pool/buffer) now instead of on the first `encode_image`
    /// call, for first-frame latency; the exportable VMA blocks the NV12 image
    /// rides through come from the device's allocator.
    pub fn prepare_gpu_encode_resources(&mut self) -> Result<(), VideoError> {
        self.rgb_to_nv12_converter_prepared_on_first_use()
            .map(|_| ())
    }

    /// The RGB→NV12 converter, created on the first call.
    pub(crate) fn rgb_to_nv12_converter_prepared_on_first_use(
        &mut self,
    ) -> Result<&mut crate::rgb_to_nv12::RgbToNv12Converter, VideoError> {
        let converter = match self.rgb_to_nv12.take() {
            Some(prepared) => prepared,
            None => {
                let (aligned_w, aligned_h) = self.aligned_extent();
                let codec_flag = match self.config.codec {
                    Codec::H264 => vk::VideoCodecOperationFlagsKHR::ENCODE_H264,
                    Codec::H265 => vk::VideoCodecOperationFlagsKHR::ENCODE_H265,
                };
                unsafe {
                    crate::rgb_to_nv12::RgbToNv12Converter::new(
                        &self.ctx,
                        aligned_w,
                        aligned_h,
                        self.compute_queue_family,
                        self.compute_queue,
                        self.encode_queue_family,
                        codec_flag,
                        ENCODES_IN_FLIGHT,
                    )?
                }
            }
        };
        Ok(self.rgb_to_nv12.insert(converter))
    }
}

/// The layout a source published in `published_layout` is sampled in, and
/// the barrier into it when that is not the layout it was published in;
/// refused, naming `refusing_entry_point`, for a source published in a layout
/// no sampled image is read in.
fn the_sampled_layout_of_a_source_published_in(
    refusing_entry_point: &str,
    rgba_image: vk::Image,
    published_layout: VulkanLayout,
) -> Result<
    (
        SampledImageReadLayout,
        Option<crate::rgb_to_nv12::RgbaSourceImageBarrierIntoItsSampledLayout>,
    ),
    VideoError,
> {
    let rgba_image_layout = SampledImageReadLayout::to_read_an_image_published_in(published_layout)
        .map_err(|refusal| VideoError::Rhi(format!("{refusing_entry_point}: {refusal}")))?;
    let rgba_source_barrier = (VulkanLayout::from(rgba_image_layout) != published_layout)
        .then_some(
            crate::rgb_to_nv12::RgbaSourceImageBarrierIntoItsSampledLayout {
                rgba_image,
                published_layout: published_layout.as_vk(),
            },
        );
    Ok((rgba_image_layout, rgba_source_barrier))
}

impl Drop for SimpleEncoder {
    fn drop(&mut self) {
        unsafe {
            // Only a configured encoder has submitted work; one whose
            // configure was refused, such as at the driver's video session
            // limit, has nothing in flight and must not stall every other
            // session on the shared device.
            if self.configured {
                let _ = self.codec_device.wait_idle();
            }

            // Drop RGB→NV12 converter first (owns Vulkan objects).
            drop(self.rgb_to_nv12.take());

            // Destroy transfer resources
            if self.transfer_fence != vk::Fence::null() {
                self.device.destroy_fence(self.transfer_fence, None);
            }
            if self.transfer_pool != vk::CommandPool::null() {
                self.device.destroy_command_pool(self.transfer_pool, None);
            }

            let allocator = self.ctx.allocator();

            // Destroy staging buffer + allocation (VMA handles unmap)
            if self.staging_buffer != vk::Buffer::null() {
                allocator.destroy_buffer(self.staging_buffer, self.staging_allocation);
                self.staging_mapped_ptr = ptr::null_mut();
            }

            // Destroy source image view, then image + allocation
            if self.source_view != vk::ImageView::null() {
                self.device.destroy_image_view(self.source_view, None);
            }
            if self.source_image != vk::Image::null() {
                allocator.destroy_image(self.source_image, self.source_allocation);
            }

            // --- Encoder resource cleanup (merged from former Encoder Drop) ---
            if self.configured {
                self.destroy_the_encodes_in_flight();

                // Query pool teardown is owned by VulkanQueryPool::Drop
                // (runs vkDestroyQueryPool under the device resource lock).
                self.query_pool = None;

                // Destroy command pool (frees command buffers)
                if self.command_pool != vk::CommandPool::null() {
                    self.device.destroy_command_pool(self.command_pool, None);
                }

                // Destroy DPB image views (per-slot) — the underlying
                // `VkImage`s are owned by `dpb_texture` /
                // `dpb_separate_textures`, dropped below.
                for slot in &self.dpb_slots {
                    if slot.view != vk::ImageView::null() {
                        self.device.destroy_image_view(slot.view, None);
                    }
                }
                // Destroy DPB textures (shared-layered or separate-per-slot).
                // Each wrapper's Drop impl runs `vmaDestroyImage`.
                self.dpb_texture = None;
                self.dpb_separate_textures.clear();

                // Session parameters Arc dropped first → its destructor
                // runs `vkDestroyVideoSessionParametersKHR` before the
                // session Arc lets `VulkanVideoSession::drop` run
                // `vkDestroyVideoSessionKHR` + free the bound memory.
                // Vulkan spec requires parameters to outlive the session
                // they parent under; the Arc back-ref on
                // `VulkanVideoSessionParameters` makes that invariant
                // unbreakable from Rust.
                self.session_params_arc = None;
                self.session_params = vk::VideoSessionParametersKHR::null();
                self.video_session_arc = None;
                self.video_session = vk::VideoSessionKHR::null();
            }

            // NOTE: device and instance are dropped via Drop impls on the
            // cloned types inside VulkanVideoEncodeContext (which is Arc'd).
            // We must NOT double-destroy them here.
        }
    }
}
