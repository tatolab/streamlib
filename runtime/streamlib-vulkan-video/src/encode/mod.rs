// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Public encoder API for the codec layer.
//!
//! [`SimpleEncoder`] wraps the internal encoder pipeline (video session,
//! DPB, command buffers, query pool) and encodes raw NV12 pixels or an RGBA
//! texture another process wrote; [`crate::RgbaPixelBufferVideoEncoder`]
//! feeds it RGBA pixel buffers.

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
mod encode_refusals_tests;
#[cfg(test)]
mod encode_slot_ring_tests;
#[cfg(test)]
mod encode_sources_tests;
#[cfg(test)]
mod encode_stalls_tests;
#[cfg(test)]
mod encodes_in_flight_tests;
#[cfg(test)]
mod pixel_buffer_copy_tests;
#[cfg(test)]
mod source_leaked_if_let_go_of_early;
#[cfg(test)]
mod tests;

pub use config::{
    Codec, EncodePacket, FrameType, Preset, RateControlMode, SimpleEncoderConfig,
    default_effort_level,
};
pub use encodes_in_flight::{
    ENCODES_IN_FLIGHT, EncodeFinished, EncodeSubmission, FrameNotHandedToTheEncoder,
    KeptUntilTheGpuIsDoneWithIt, LONGEST_A_TEARDOWN_WAITS, LONGEST_AN_ENCODE_IS_WAITED_FOR,
    SourceStillReadByTheGpu,
};
pub(crate) use encodes_in_flight::{TimelineValueOnTheGpu, create_timeline_at_zero};
pub use session_parameters::SPS_VUI_CHROMA_SAMPLE_LOC_TYPE;

use std::ptr;
use std::sync::Arc;
use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;
use vulkanalia_vma as vma;

use streamlib_consumer_rhi::{
    ConsumerVulkanTexture, SampledImageReadLayout, VulkanLayout, VulkanTextureLike as _,
};

use crate::rgb_to_nv12::{
    LAYOUTS_A_TEXTURE_THE_ENCODER_READS_IS_PUBLISHED_IN, TEXTURE_FORMATS_THE_ENCODER_READS,
};
use crate::vk_video_encoder::vk_encoder_config_h264::EncoderConfigH264;
use crate::vk_video_encoder::vk_encoder_config_h265::EncoderConfigH265;
use crate::vk_video_encoder::vk_video_encoder_h264::VkVideoEncoderH264;
use crate::vk_video_encoder::vk_video_encoder_h265::VkVideoEncoderH265;
use crate::vk_video_encoder::vk_video_gop_structure::{GopState, VkVideoGopStructure};
use crate::{
    RgbaImageOnTheCodecDevice, VideoError, VulkanVideoCodecDevice, VulkanVideoEncodeContext,
};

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
    // Whether an IDR's packet with the header before it was handed out: the
    // first IDR handed out carries it, whichever frame that is.
    pub(crate) a_header_was_handed_out: bool,

    // The device every submit and allocation rides through.
    pub(crate) codec_device: Arc<dyn VulkanVideoCodecDevice>,

    // How many of the next submits to the encode queue a test refuses.
    #[cfg(test)]
    pub(crate) encode_queue_submits_refused_for_a_test: u32,
}

// SAFETY: `staging_mapped_ptr` names memory this encoder alone owns, mapped
// until it drops, and neither a mapping nor a Vulkan or VMA handle belongs to
// the thread that made it.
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
    // These let callers work on the encoder's own device.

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
    /// codec alignment requirements. An RGBA source only has to cover the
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

    /// Hand a GPU-resident RGBA image to the encoder and return once its
    /// conversion and encode are submitted: the RGB→NV12 compute shader
    /// converts it on the GPU, on a converter made on the first frame, and
    /// the encode reads the result. Its packet is read back by
    /// [`take_the_finished_encodes`](Self::take_the_finished_encodes) or
    /// [`wait_for_every_encode_in_flight`](Self::wait_for_every_encode_in_flight)
    /// once the GPU has encoded it. The encoder keeps `rgba_image` until the
    /// GPU is done with it, whatever comes of the frame, so the caller may
    /// drop its own at once; written again before
    /// [`first_frame_the_gpu_still_holds`](Self::first_frame_the_gpu_still_holds)
    /// is past the frame, the frame encodes whichever pixels the GPU reads.
    ///
    /// `rgba_image_layout` is the layout the image is in once the work already
    /// on the compute queue is done, on the caller's word. A source covering
    /// the configured picture area but smaller than the codec-aligned extent
    /// is legal: the converter edge-replicates into the alignment padding the
    /// SPS conformance crop hides. A source smaller than the configured
    /// picture area is refused naming both extents — encoding it would smear
    /// its edge pixels across the missing picture region — and so is one of
    /// another device. Refused after its conversion reached the GPU, the
    /// frame names what the GPU still reads in
    /// [`FrameNotHandedToTheEncoder::still_read_by_the_gpu`].
    pub(crate) fn submit_image(
        &mut self,
        rgba_image: Arc<RgbaImageOnTheCodecDevice>,
        rgba_image_layout: SampledImageReadLayout,
        timestamp_ns: Option<i64>,
    ) -> Result<EncodeSubmission, FrameNotHandedToTheEncoder> {
        let this_entry_point = "submit_image";
        let (source_width, source_height) = (rgba_image.width(), rgba_image.height());
        self.refuse_a_source_of_another_device(
            this_entry_point,
            "image",
            rgba_image.codec_device().device(),
        )?;
        self.refuse_a_source_short_of_the_configured_picture_area(
            this_entry_point,
            source_width,
            source_height,
        )?;
        // SAFETY: the view is `rgba_image`'s, made on this encoder's device
        // over the whole image, and lives as long as it does. The layout is
        // the caller's word: `RgbaPixelBufferVideoEncoder`, the only caller
        // outside tests, names the one its canvas's landed copy left it in.
        unsafe {
            self.submit_rgba_source(
                &crate::rgb_to_nv12::RgbaSourceOfAConversion {
                    rgba_image_view: rgba_image.view(),
                    rgba_image_layout,
                    rgba_source_barrier: None,
                    source_width,
                    source_height,
                    producers_write: None,
                    owned_by_another_process: None,
                },
                rgba_image,
                timestamp_ns,
            )
        }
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
    /// read it. It samples the texture in the layout it was published in when
    /// a sampled image may be read in it, and otherwise barriers it into
    /// `SHADER_READ_ONLY_OPTIMAL` first.
    ///
    /// Refused, naming what is wrong, before anything reaches the GPU: a
    /// texture or a timeline of another device, a texture of a format not in
    /// [`TEXTURE_FORMATS_THE_ENCODER_READS`], one made without `SAMPLED`
    /// usage, and one published in `UNDEFINED` or in a layout no producer of
    /// such a texture leaves it in. That the texture is in the layout it was
    /// published in is the producer's word, which nothing here can check.
    ///
    /// The encoder keeps `produced` until the GPU is done with it, whatever
    /// comes of the frame, so the caller may drop its own references at once.
    /// The texture is the producer's to reuse only once the GPU lets the
    /// frame go, as
    /// [`first_frame_the_gpu_still_holds`](Self::first_frame_the_gpu_still_holds)
    /// says; the caller republishes the returned layout then. Refused after
    /// its conversion reached the GPU, the frame names what the GPU still
    /// reads in [`FrameNotHandedToTheEncoder::still_read_by_the_gpu`].
    pub fn submit_rgba_texture_produced_in_another_process(
        &mut self,
        produced: crate::rgb_to_nv12::RgbaTextureProducedInAnotherProcess,
        timestamp_ns: Option<i64>,
    ) -> Result<(EncodeSubmission, VulkanLayout), FrameNotHandedToTheEncoder> {
        let this_entry_point = "submit_rgba_texture_produced_in_another_process";
        let produced = Arc::new(produced);
        let texture = &produced.texture;
        self.refuse_a_source_of_another_device(
            this_entry_point,
            "texture",
            texture.vulkan_device().device(),
        )?;
        if let Some(produce_done) = &produced.produce_done {
            self.refuse_a_source_of_another_device(
                this_entry_point,
                "produce_done timeline",
                produce_done.vulkan_device().device(),
            )?;
        }
        refuse_a_texture_no_conversion_samples(this_entry_point, texture)?;
        let (rgba_image_layout, rgba_source_barrier) = the_sampled_layout_of_a_source_published_in(
            this_entry_point,
            texture.image(),
            produced.published_layout,
        )?;
        self.refuse_a_source_short_of_the_configured_picture_area(
            this_entry_point,
            texture.width(),
            texture.height(),
        )?;
        let rgba_image_view = texture.image_view().map_err(VideoError::from)?;
        let (producers_write, owned_by_another_process) =
            produced.the_write_to_wait_for_and_the_ownership()?;
        // SAFETY: the texture, its view and its timeline are `produced`'s, on
        // this encoder's device, and live as long as it does. The layout is
        // the one the producer says it published the texture in, which cannot
        // be checked from here.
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
                produced.clone(),
                timestamp_ns,
            )
        }?;
        Ok((submission, rgba_image_layout.into()))
    }

    /// Refused, naming `refusing_entry_point` and `source`, unless `source`
    /// lives on the encoder's device: a handle of another device means nothing
    /// there.
    pub(crate) fn refuse_a_source_of_another_device(
        &self,
        refusing_entry_point: &str,
        source: &str,
        source_device: &vulkanalia::Device,
    ) -> Result<(), VideoError> {
        if source_device.handle() == self.device.handle() {
            return Ok(());
        }
        Err(VideoError::Configuration(format!(
            "{refusing_entry_point}: the {source} is on another Vulkan device than the encoder, \
             {:?} and not {:?}",
            source_device.handle(),
            self.device.handle()
        )))
    }

    /// A source smaller than the configured picture area is refused naming
    /// both extents — encoding it would smear its edge pixels across the
    /// missing picture region.
    pub(crate) fn refuse_a_source_short_of_the_configured_picture_area(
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

    /// Eagerly allocate the GPU resources an RGBA source is converted with.
    ///
    /// Creates the RGB→NV12 converter (an NV12 VkImage, per-plane views, compute
    /// pipeline, command pool/buffer) now instead of on the first RGBA frame,
    /// for first-frame latency; the exportable VMA blocks the NV12 image rides
    /// through come from the device's allocator.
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

/// Refused, naming `refusing_entry_point`, unless `texture` is of a format the
/// encoder reads and was made to be sampled.
fn refuse_a_texture_no_conversion_samples(
    refusing_entry_point: &str,
    texture: &ConsumerVulkanTexture,
) -> Result<(), VideoError> {
    if !TEXTURE_FORMATS_THE_ENCODER_READS.contains(&texture.format()) {
        return Err(VideoError::Configuration(format!(
            "{refusing_entry_point}: the encoder reads no {} texture",
            texture.format().wire_name()
        )));
    }
    let usage = texture.vk_image_usage_flags();
    if !usage.contains(vk::ImageUsageFlags::SAMPLED) {
        return Err(VideoError::Configuration(format!(
            "{refusing_entry_point}: the texture was made without SAMPLED usage, with {usage:?}, \
             and the encoder samples it"
        )));
    }
    Ok(())
}

/// The layout a source published in `published_layout` is sampled in, and
/// the barrier into it when that is not the layout it was published in;
/// refused, naming `refusing_entry_point`, for a source published in
/// `UNDEFINED` or in a layout no producer leaves a texture the encoder reads
/// in.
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
        .map_err(|refusal| {
            VideoError::Configuration(format!("{refusing_entry_point}: {refusal}"))
        })?;
    if !LAYOUTS_A_TEXTURE_THE_ENCODER_READS_IS_PUBLISHED_IN.contains(&published_layout) {
        return Err(VideoError::Configuration(format!(
            "{refusing_entry_point}: no texture the encoder reads is published in layout {}",
            published_layout.0
        )));
    }
    let rgba_source_barrier = (VulkanLayout::from(rgba_image_layout) != published_layout)
        .then_some(
            crate::rgb_to_nv12::RgbaSourceImageBarrierIntoItsSampledLayout {
                rgba_image,
                published_layout: published_layout.as_vk(),
            },
        );
    Ok((rgba_image_layout, rgba_source_barrier))
}

impl SimpleEncoder {
    /// Leave every resource the GPU may still use as it is, never destroyed,
    /// rather than destroy it under the GPU; raw handles are left by not
    /// destroying them, and the source of each frame on the GPU goes with the
    /// ring that keeps it.
    fn leave_what_the_gpu_may_still_use(&mut self) {
        std::mem::forget(self.rgb_to_nv12.take());
        std::mem::forget(self.encodes_in_flight.take());
        std::mem::forget(self.query_pool.take());
        std::mem::forget(self.dpb_texture.take());
        std::mem::forget(std::mem::take(&mut self.dpb_separate_textures));
        std::mem::forget(self.session_params_arc.take());
        std::mem::forget(self.video_session_arc.take());
    }
}

impl Drop for SimpleEncoder {
    fn drop(&mut self) {
        unsafe {
            // Only a configured encoder has submitted work; one whose
            // configure was refused, such as at the driver's video session
            // limit, has nothing in flight and must not stall every other
            // session on the shared device.
            if self.configured && !self.the_gpu_is_done_with_every_submission() {
                self.leave_what_the_gpu_may_still_use();
                return;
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
