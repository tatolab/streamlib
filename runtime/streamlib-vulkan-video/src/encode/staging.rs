// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! NV12 staging upload, image layout transitions, and GPU-resident RGBA
//! encode path (RGB→NV12 compute shader).

use std::ptr;
use std::sync::Arc;
use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;
use vulkanalia_vma::{self as vma, Alloc};

use crate::{
    VideoError, VideoResult, VulkanVideoCodecDevice, VulkanVideoCodecQueue,
    VulkanVideoEncodeContext,
};

use super::SimpleEncoder;
use super::config::{Codec, EncodePacket, FrameType, SimpleEncoderConfig};
use super::encodes_in_flight::{
    EncodeInFlight, EncodeSubmission, FrameNotHandedToTheEncoder, FrameSubmittedForEncode,
    KeptUntilTheGpuIsDoneWithIt, NextEncodeSlot, SourceStillReadByTheGpu, TimelineValueOnTheGpu,
    submit_the_encode,
};

impl SimpleEncoder {
    /// Create the encoder on `codec_device`'s queues.
    pub(crate) unsafe fn create_on_codec_device(
        config: SimpleEncoderConfig,
        codec_device: Arc<dyn VulkanVideoCodecDevice>,
        encode_queue: VulkanVideoCodecQueue,
        transfer_queue: VulkanVideoCodecQueue,
        compute_queue: VulkanVideoCodecQueue,
    ) -> Result<SimpleEncoder, VideoError> {
        unsafe {
            let codec_flag = match config.codec {
                Codec::H264 => vk::VideoCodecOperationFlagsKHR::ENCODE_H264,
                Codec::H265 => vk::VideoCodecOperationFlagsKHR::ENCODE_H265,
            };
            let device = codec_device.device().clone();
            let ctx = Arc::new(VulkanVideoEncodeContext::new(Arc::clone(&codec_device))?);
            let transfer_queue_family = transfer_queue.queue_family_index;
            let encode_queue_family = encode_queue.queue_family_index;
            let compute_queue_family = compute_queue.queue_family_index;
            let transfer_queue = transfer_queue.queue;
            let encode_queue = encode_queue.queue;
            let compute_queue = compute_queue.queue;

            let enc_config = config.to_encode_config();
            let gop = config.to_gop_structure();
            let prepend_header = config.effective_prepend_header();

            let mut this = SimpleEncoder {
                device: device.clone(),
                ctx: ctx.clone(),
                codec_flag,
                encode_config: None,
                video_session: vk::VideoSessionKHR::null(),
                video_session_arc: None,
                session_params: vk::VideoSessionParametersKHR::null(),
                session_params_arc: None,
                dpb_texture: None,
                dpb_separate_textures: Vec::new(),
                dpb_slots: Vec::new(),
                command_pool: vk::CommandPool::null(),
                query_pool: None,
                encodes_in_flight: None,
                finished_and_not_yet_taken: Vec::new(),
                submissions_handed: 0,
                frame_count: 0,
                encode_order_count: 0,
                poc_counter: 0,
                session_initialized: false,
                aligned_width: 0,
                aligned_height: 0,
                configured: false,
                effective_quality_level: 0,
                h265_encoder: None,
                h265_config: None,
                h264_encoder: None,
                h264_config: None,
                source_image: vk::Image::null(),
                source_view: vk::ImageView::null(),
                source_allocation: std::mem::zeroed(),
                staging_buffer: vk::Buffer::null(),
                staging_allocation: std::mem::zeroed(),
                staging_mapped_ptr: ptr::null_mut(),
                staging_size: 0,
                transfer_pool: vk::CommandPool::null(),
                transfer_cb: vk::CommandBuffer::null(),
                transfer_fence: vk::Fence::null(),
                transfer_queue,
                transfer_queue_family,
                encode_queue,
                encode_queue_family,
                compute_queue,
                compute_queue_family,
                rgb_to_nv12: None,
                gop,
                gop_state: Default::default(),
                frame_counter: 0,
                force_idr_flag: false,
                reorder_buffer: Vec::new(),
                cached_header: Vec::new(),
                config,
                prepend_header,
                a_header_was_handed_out: false,
                codec_device: Arc::clone(&codec_device),
                #[cfg(test)]
                encode_queue_submits_refused_for_a_test: 0,
                #[cfg(test)]
                holding_a_slot_refused_for_a_test: false,
            };

            // Configure encoder (creates video session, DPB, etc.).
            this.configure(&enc_config)?;

            // The parameter sets prepended to every sync point are the only
            // entry point a mid-stream decoder gets, so neither a failed
            // extraction nor a framing the engine's own NAL reader cannot
            // find them in may pass silently — that is a stream that encodes
            // for a whole run and decodes to nothing.
            let raw_header = this.extract_header()?;
            this.cached_header = super::vui_patch::patch_header_timing(
                &raw_header,
                this.codec_flag,
                this.config.fps,
                1,
            );
            if let Some(refusal) = crate::why_no_decoder_could_enter_on_these_parameter_sets(
                &this.cached_header,
                this.config.codec,
            ) {
                return Err(VideoError::BitstreamError(format!(
                    "encoder session parameter sets open no decodable stream: {refusal}"
                )));
            }
            let (aligned_w, aligned_h) = this.aligned_extent();

            // Source NV12 image.
            let mut h264_profile = vk::VideoEncodeH264ProfileInfoKHR::builder()
                .std_profile_idc(this.h264_profile_idc());
            let mut h265_profile = vk::VideoEncodeH265ProfileInfoKHR::builder()
                .std_profile_idc(vk::video::STD_VIDEO_H265_PROFILE_IDC_MAIN);
            let mut src_encode_usage = vk::VideoEncodeUsageInfoKHR::builder()
                .tuning_mode(vk::VideoEncodeTuningModeKHR::LOW_LATENCY);

            let mut profile_info = vk::VideoProfileInfoKHR::builder()
                .video_codec_operation(codec_flag)
                .chroma_subsampling(vk::VideoChromaSubsamplingFlagsKHR::_420)
                .luma_bit_depth(vk::VideoComponentBitDepthFlagsKHR::_8)
                .chroma_bit_depth(vk::VideoComponentBitDepthFlagsKHR::_8)
                .push_next(&mut src_encode_usage);

            if codec_flag == vk::VideoCodecOperationFlagsKHR::ENCODE_H264 {
                profile_info = profile_info.push_next(&mut h264_profile);
            } else {
                profile_info = profile_info.push_next(&mut h265_profile);
            }

            let profile_list = vk::VideoProfileListInfoKHR::builder()
                .profiles(std::slice::from_ref(&profile_info));

            let src_queue_families = [transfer_queue_family, encode_queue_family];
            let mut src_image_info = vk::ImageCreateInfo::builder()
                .image_type(vk::ImageType::_2D)
                .format(vk::Format::G8_B8R8_2PLANE_420_UNORM)
                .extent(vk::Extent3D {
                    width: aligned_w,
                    height: aligned_h,
                    depth: 1,
                })
                .mip_levels(1)
                .array_layers(1)
                .samples(vk::SampleCountFlags::_1)
                .tiling(vk::ImageTiling::OPTIMAL)
                .usage(
                    vk::ImageUsageFlags::VIDEO_ENCODE_SRC_KHR | vk::ImageUsageFlags::TRANSFER_DST,
                )
                .initial_layout(vk::ImageLayout::UNDEFINED);

            if transfer_queue_family != encode_queue_family {
                src_image_info = src_image_info
                    .sharing_mode(vk::SharingMode::CONCURRENT)
                    .queue_family_indices(&src_queue_families);
            } else {
                src_image_info = src_image_info.sharing_mode(vk::SharingMode::EXCLUSIVE);
            }

            src_image_info.next =
                &*profile_list as *const vk::VideoProfileListInfoKHR as *const std::ffi::c_void;

            let allocator = ctx.allocator();
            let src_alloc_options = vma::AllocationOptions {
                required_flags: vk::MemoryPropertyFlags::DEVICE_LOCAL,
                ..Default::default()
            };
            let (source_image, source_allocation) = {
                let _device_lock = codec_device.lock_device();
                allocator.create_image(src_image_info, &src_alloc_options)
            }
            .map_err(VideoError::from)?;

            let mut source_ycbcr_info =
                vk::SamplerYcbcrConversionInfo::builder().conversion(ctx.nv12_ycbcr_conversion());
            let source_view = device.create_image_view(
                &vk::ImageViewCreateInfo::builder()
                    .image(source_image)
                    .view_type(vk::ImageViewType::_2D)
                    .format(vk::Format::G8_B8R8_2PLANE_420_UNORM)
                    .subresource_range(vk::ImageSubresourceRange {
                        aspect_mask: vk::ImageAspectFlags::COLOR,
                        base_mip_level: 0,
                        level_count: 1,
                        base_array_layer: 0,
                        layer_count: 1,
                    })
                    .push_next(&mut source_ycbcr_info),
                None,
            )?;

            let staging_size = (aligned_w * aligned_h * 3 / 2) as usize;
            let stg_create_info = vk::BufferCreateInfo::builder()
                .size(staging_size as u64)
                .usage(vk::BufferUsageFlags::TRANSFER_SRC)
                .sharing_mode(vk::SharingMode::EXCLUSIVE);
            let stg_alloc_options = vma::AllocationOptions {
                flags: vma::AllocationCreateFlags::MAPPED
                    | vma::AllocationCreateFlags::HOST_ACCESS_SEQUENTIAL_WRITE,
                required_flags: vk::MemoryPropertyFlags::HOST_VISIBLE
                    | vk::MemoryPropertyFlags::HOST_COHERENT,
                ..Default::default()
            };
            let (staging_buffer, staging_allocation) = {
                let _device_lock = codec_device.lock_device();
                allocator.create_buffer(stg_create_info, &stg_alloc_options)
            }
            .map_err(VideoError::from)?;
            let stg_info = allocator.get_allocation_info(staging_allocation);
            let staging_mapped_ptr = stg_info.pMappedData as *mut u8;
            if staging_mapped_ptr.is_null() {
                allocator.destroy_buffer(staging_buffer, staging_allocation);
                return Err(VideoError::Vulkan(vk::Result::ERROR_MEMORY_MAP_FAILED));
            }

            let transfer_pool = device.create_command_pool(
                &vk::CommandPoolCreateInfo::builder()
                    .queue_family_index(transfer_queue_family)
                    .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
                None,
            )?;
            let transfer_cb = device.allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::builder()
                    .command_pool(transfer_pool)
                    .level(vk::CommandBufferLevel::PRIMARY)
                    .command_buffer_count(1),
            )?[0];
            let transfer_fence = device.create_fence(&vk::FenceCreateInfo::default(), None)?;

            this.source_image = source_image;
            this.source_view = source_view;
            this.source_allocation = source_allocation;
            this.staging_buffer = staging_buffer;
            this.staging_allocation = staging_allocation;
            this.staging_mapped_ptr = staging_mapped_ptr;
            this.staging_size = staging_size;
            this.transfer_pool = transfer_pool;
            this.transfer_cb = transfer_cb;
            this.transfer_fence = transfer_fence;

            Ok(this)
        }
    }

    /// Upload NV12 data, encode one frame, and return its packet after any
    /// frame handed before it that was still in flight: the one source image
    /// is read by every frame uploaded, so each is read back before the next
    /// is uploaded.
    pub(crate) unsafe fn upload_and_encode(
        &mut self,
        nv12_data: &[u8],
        frame_type: FrameType,
        display_pts: u64,
        timestamp_ns: Option<i64>,
    ) -> Result<Vec<EncodePacket>, VideoError> {
        // A frame the GPU still holds, as one reported stalled is held, still
        // reads the source image, so nothing is uploaded over it; an IDR
        // refused here is owed to the next frame taken.
        if self.frames_in_flight() > 0
            && let Err(refused) = self.hand_out_every_encode_in_flight_later()
        {
            self.force_idr_flag |= frame_type == FrameType::Idr;
            return Err(refused);
        }
        unsafe {
            let width = self.config.width;
            let height = self.config.height;
            let enc_cfg = self
                .encode_config()
                .expect("configure() sets encode_config, and every constructor calls it");
            let aligned_w = enc_cfg.aligned_width();
            let aligned_h = enc_cfg.aligned_height();

            // Upload NV12 data to staging buffer
            let y_size = (width * height) as usize;
            let uv_size = (width * height / 2) as usize;
            let copy_size = y_size + uv_size;
            ptr::copy_nonoverlapping(
                nv12_data.as_ptr(),
                self.staging_mapped_ptr,
                copy_size.min(self.staging_size),
            );

            // Record transfer commands: barrier -> copy -> barrier
            self.device
                .reset_command_buffer(self.transfer_cb, vk::CommandBufferResetFlags::empty())?;

            self.device.begin_command_buffer(
                self.transfer_cb,
                &vk::CommandBufferBeginInfo::builder()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )?;

            // Barrier: UNDEFINED -> TRANSFER_DST
            let barrier_to_transfer = vk::ImageMemoryBarrier2::builder()
                .src_stage_mask(vk::PipelineStageFlags2::NONE)
                .src_access_mask(vk::AccessFlags2::empty())
                .dst_stage_mask(vk::PipelineStageFlags2::COPY)
                .dst_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
                .old_layout(vk::ImageLayout::UNDEFINED)
                .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(self.source_image)
                .subresource_range(vk::ImageSubresourceRange {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    base_mip_level: 0,
                    level_count: 1,
                    base_array_layer: 0,
                    layer_count: 1,
                });

            let image_barriers_to_transfer = [barrier_to_transfer];
            let dep_to_transfer =
                vk::DependencyInfo::builder().image_memory_barriers(&image_barriers_to_transfer);
            self.device
                .cmd_pipeline_barrier2(self.transfer_cb, &dep_to_transfer);

            // Copy Y plane
            let y_region = vk::BufferImageCopy::builder()
                .image_subresource(vk::ImageSubresourceLayers {
                    aspect_mask: vk::ImageAspectFlags::PLANE_0,
                    mip_level: 0,
                    base_array_layer: 0,
                    layer_count: 1,
                })
                .image_extent(vk::Extent3D {
                    width: aligned_w,
                    height: aligned_h,
                    depth: 1,
                });

            // Copy UV plane
            let uv_region = vk::BufferImageCopy::builder()
                .buffer_offset(y_size as u64)
                .image_subresource(vk::ImageSubresourceLayers {
                    aspect_mask: vk::ImageAspectFlags::PLANE_1,
                    mip_level: 0,
                    base_array_layer: 0,
                    layer_count: 1,
                })
                .image_extent(vk::Extent3D {
                    width: aligned_w / 2,
                    height: aligned_h / 2,
                    depth: 1,
                });

            self.device.cmd_copy_buffer_to_image(
                self.transfer_cb,
                self.staging_buffer,
                self.source_image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[y_region, uv_region],
            );

            // Barrier: TRANSFER_DST -> VIDEO_ENCODE_SRC
            let barrier_to_encode = vk::ImageMemoryBarrier2::builder()
                .src_stage_mask(vk::PipelineStageFlags2::COPY)
                .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
                .dst_stage_mask(vk::PipelineStageFlags2::NONE)
                .dst_access_mask(vk::AccessFlags2::empty())
                .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                .new_layout(vk::ImageLayout::VIDEO_ENCODE_SRC_KHR)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(self.source_image)
                .subresource_range(vk::ImageSubresourceRange {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    base_mip_level: 0,
                    level_count: 1,
                    base_array_layer: 0,
                    layer_count: 1,
                });

            let image_barriers_to_encode = [barrier_to_encode];
            let dep_to_encode =
                vk::DependencyInfo::builder().image_memory_barriers(&image_barriers_to_encode);
            self.device
                .cmd_pipeline_barrier2(self.transfer_cb, &dep_to_encode);

            self.device.end_command_buffer(self.transfer_cb)?;

            // Submit transfer
            let cb_submit = vk::CommandBufferSubmitInfo::builder()
                .command_buffer(self.transfer_cb)
                .build();
            let cb_submits = [cb_submit];
            let submit = vk::SubmitInfo2::builder()
                .command_buffer_infos(&cb_submits)
                .build();

            self.device.reset_fences(&[self.transfer_fence])?;
            self.codec_device.submit_to_queue(
                self.transfer_queue,
                &[submit],
                self.transfer_fence,
            )?;
            self.device
                .wait_for_fences(&[self.transfer_fence], true, u64::MAX)?;

            // Encode
            let slot = self.free_the_next_encode_slot()?;
            self.submit_frame_for_encode(FrameSubmittedForEncode {
                source_view: self.source_view,
                frame_type,
                display_pts,
                timestamp_ns,
                slot,
                source_written_on_the_gpu: None,
                source: None,
            })?;
            self.every_packet_once_every_encode_in_flight_finished()
        }
    }

    /// Convert `source` into the next encode slot's NV12 picture on the GPU
    /// and hand the encode that reads it to the encode queue, waiting on the
    /// CPU only when every slot holds a frame not yet handed out. A frame
    /// whose encode did not reach the queue after its conversion did keeps
    /// its slot, and its source stays read, until the conversion is done.
    ///
    /// `source_kept` is dropped once the GPU is done with the frame, or here
    /// when the frame is refused before any of it reached the GPU.
    ///
    /// # Safety
    /// `source.rgba_image_view` is a view on the encoder's device over an
    /// image of the source's extent, in the layout `source` states; it, the
    /// image and every timeline `source` names live as long as `source_kept`.
    pub(crate) unsafe fn submit_rgba_source(
        &mut self,
        source: &crate::rgb_to_nv12::RgbaSourceOfAConversion<'_>,
        source_kept: KeptUntilTheGpuIsDoneWithIt,
        timestamp_ns: Option<i64>,
    ) -> Result<EncodeSubmission, FrameNotHandedToTheEncoder> {
        let slot = self.free_the_next_encode_slot()?;
        let converter = self.rgb_to_nv12_converter_prepared_on_first_use()?;
        let converted = unsafe { converter.convert_into_slot(slot.slot_index, source) }?;
        // B-frames are not supported for the GPU image path, since GPU images
        // can't be buffered for reordering; one is promoted to P.
        let mut frame_type = self.decide_frame_type();
        if frame_type == FrameType::B {
            frame_type = FrameType::P;
        }
        let display_pts = self.frame_counter;
        let submitted = unsafe {
            self.submit_frame_for_encode(FrameSubmittedForEncode {
                source_view: converted.nv12_view,
                frame_type,
                display_pts,
                timestamp_ns,
                slot,
                source_written_on_the_gpu: Some(converted.converted),
                source: Some(source_kept.clone()),
            })
        };
        let submission = match submitted {
            Ok(submission) => submission,
            Err(why) => {
                // The frame's picture never reached the reference pictures
                // the next frame predicts from, so the next opens a group.
                self.force_idr_flag = true;
                let held = self.hold_the_slot_of_a_frame_converted_and_not_encoded(
                    slot,
                    converted.converted,
                    frame_type,
                    display_pts,
                    source_kept.clone(),
                );
                if held.is_err() {
                    // Nothing says when the conversion is done with it.
                    std::mem::forget(source_kept);
                }
                return Err(FrameNotHandedToTheEncoder {
                    why,
                    still_read_by_the_gpu: held.ok().map(|submission| SourceStillReadByTheGpu {
                        submission,
                        source_left_in: source.rgba_image_layout.into(),
                    }),
                });
            }
        };
        self.frame_counter += 1;
        Ok(submission)
    }

    /// Keep `slot`, whose conversion signals `converted` and whose encode
    /// did not reach the queue, and the `source` it reads, until the GPU is
    /// done with them: the encode queue signals the slot's value once the
    /// conversion is done, or, where even that submit is refused, the slot
    /// waits on the conversion itself.
    fn hold_the_slot_of_a_frame_converted_and_not_encoded(
        &mut self,
        slot: NextEncodeSlot,
        converted: TimelineValueOnTheGpu,
        frame_type: FrameType,
        display_pts: u64,
        source: KeptUntilTheGpuIsDoneWithIt,
    ) -> VideoResult<EncodeSubmission> {
        self.unless_a_test_refuses_to_hold_a_slot()?;
        let encoded = self.the_encodes_in_flight()?.encoded_at(slot.encoded_value);
        let signaled_in_the_queues_order = self
            .unless_a_test_refuses_this_encode_queue_submit()
            .and_then(|()| unsafe {
                submit_the_encode(
                    self.codec_device.as_ref(),
                    self.encode_queue,
                    None,
                    Some(converted),
                    encoded,
                )
            });
        let done_on_the_gpu = match signaled_in_the_queues_order {
            Ok(()) => encoded,
            Err(refused) => {
                tracing::error!(
                    "the encode queue refused to signal a slot whose encode was refused: \
                     {refused}; the slot waits on its conversion"
                );
                converted
            }
        };
        let submission = self.the_next_submission();
        self.the_encodes_in_flight_mut()?.submitted(
            EncodeInFlight {
                submission,
                slot_index: slot.slot_index,
                done_on_the_gpu,
                frame_type,
                display_pts,
                timestamp_ns: None,
                handed_out: true,
                predicts_from_a_frame_not_encoded: None,
                _source: Some(source),
            },
            slot.encoded_value,
        );
        Ok(submission)
    }

    #[cfg(test)]
    fn unless_a_test_refuses_to_hold_a_slot(&self) -> VideoResult<()> {
        if self.holding_a_slot_refused_for_a_test {
            return Err(VideoError::Rhi("a test refused to hold the slot".into()));
        }
        Ok(())
    }

    #[cfg(not(test))]
    fn unless_a_test_refuses_to_hold_a_slot(&self) -> VideoResult<()> {
        Ok(())
    }

    /// Refuse the next `how_many` submits to the encode queue, each before
    /// it is submitted, as the queue refuses one it cannot take.
    #[cfg(test)]
    pub(crate) fn refuse_the_next_encode_queue_submits(&mut self, how_many: u32) {
        self.encode_queue_submits_refused_for_a_test = how_many;
    }

    #[cfg(test)]
    pub(super) fn unless_a_test_refuses_this_encode_queue_submit(&mut self) -> VideoResult<()> {
        if self.encode_queue_submits_refused_for_a_test == 0 {
            return Ok(());
        }
        self.encode_queue_submits_refused_for_a_test -= 1;
        Err(VideoError::Rhi(
            "the encode queue submit was refused for a test".into(),
        ))
    }

    #[cfg(not(test))]
    pub(super) fn unless_a_test_refuses_this_encode_queue_submit(&mut self) -> VideoResult<()> {
        Ok(())
    }
}
