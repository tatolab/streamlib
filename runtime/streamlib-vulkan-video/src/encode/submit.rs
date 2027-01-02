// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Encode frame submission: DPB slot info, rate control, codec-specific encode info assembly,
//! command recording and bitstream readback. The frame's references are planned first, in
//! `encode_frame_reference_planning`.

use std::ptr;
use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;
use vulkanalia::vk::KhrVideoEncodeQueueExtensionDeviceCommands;
use vulkanalia::vk::KhrVideoQueueExtensionDeviceCommands;

use crate::vk_video_encoder::vk_encoder_dpb_h265::{
    MAX_NUM_LIST_REF_H265, NO_REFERENCE_PICTURE_H265,
};
use crate::vk_video_encoder::vk_video_gop_structure::VkVideoGopStructure;
use crate::{VideoError, VideoResult};

use super::SimpleEncoder;
use super::config::{FrameType, RateControlMode};
use super::encode_frame_reference_planning::{CodedFrame, EncodeFrameReferencePlan};
use super::encodes_in_flight::{
    EncodeInFlight, EncodeSubmission, FrameSubmittedForEncode,
    record_the_bitstream_handed_to_the_host, record_the_wait_for_every_earlier_encode,
    submit_the_encode,
};

impl SimpleEncoder {
    /// Hand one frame to the encode queue and return once it is submitted,
    /// not once it is encoded: its packet is read back once the encoder's
    /// timeline reaches the value its slot names.
    ///
    /// # Safety
    ///
    /// `frame.source_view` is a valid view of an image the encode reads in
    /// `VIDEO_ENCODE_SRC_KHR` once `frame.source_written_on_the_gpu` is
    /// reached, and it stays valid until the frame is read back.
    pub(crate) unsafe fn submit_frame_for_encode(
        &mut self,
        frame: FrameSubmittedForEncode,
    ) -> VideoResult<EncodeSubmission> {
        let submitted = unsafe { self.record_and_submit_frame(frame) };
        if submitted.is_err() {
            // A failed frame wrote no reference picture, so the next frame
            // starts a new group instead of predicting from it.
            self.force_idr_flag = true;
        }
        submitted
    }

    unsafe fn record_and_submit_frame(
        &mut self,
        frame: FrameSubmittedForEncode,
    ) -> VideoResult<EncodeSubmission> {
        let FrameSubmittedForEncode {
            source_view,
            frame_type,
            display_pts,
            timestamp_ns,
            slot,
            source_written_on_the_gpu,
            source_kept,
        } = frame;
        unsafe {
            if !self.configured {
                return Err(VideoError::BitstreamError(
                    "Encoder not configured -- call configure() first".to_string(),
                ));
            }
            let encodes_in_flight = self.the_encodes_in_flight()?;
            let encode_slot = encodes_in_flight.slot(slot.slot_index)?;
            let command_buffer = encode_slot.command_buffer;
            let bitstream_buffer = encode_slot.bitstream_buffer.buffer();
            let bitstream_buffer_size = encode_slot.bitstream_buffer.size();
            let encoded = encodes_in_flight.encoded_at(slot.encoded_value);
            let query_index = slot.slot_index as u32;

            let aligned_w = self.aligned_width;
            let aligned_h = self.aligned_height;
            let pts = self.frame_count;
            let is_idr = frame_type == FrameType::Idr;
            // Reset POC counter on IDR frames. H.265 requires POC to restart
            // from 0 at each IDR; without this, P-frames after the second IDR
            // reference POC values that were never emitted in the bitstream.
            if is_idr {
                self.poc_counter = 0;
                // Invalidate all DPB slots on IDR -- no references should persist
                // across IDR boundaries.
                for slot in &mut self.dpb_slots {
                    slot.in_use = false;
                }
            }
            tracing::debug!(pts = pts, frame_type = frame_type.name(), "Encoding frame");

            let EncodeFrameReferencePlan {
                h264_frame_num,
                h264_poc,
                h264_ref_slot_list,
                h264_ref_slot_list_l1,
                h265_poc,
                h265_rps_result,
                h265_ref_list_result,
                is_h264,
                is_h265,
                is_reference,
                setup_slot_index,
                reference_slot_indices,
            } = self.plan_the_frame_references(frame_type, is_idr);

            let config = self
                .encode_config
                .as_ref()
                .expect("configure() sets encode_config, and every constructor calls it");
            let device = self.ctx.device();

            // --- Reset command buffer and begin recording ---
            device.reset_command_buffer(command_buffer, vk::CommandBufferResetFlags::empty())?;

            let begin_info = vk::CommandBufferBeginInfo::builder()
                .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);

            device.begin_command_buffer(command_buffer, &begin_info)?;

            // --- Reset query ---
            let query_pool_handle = self
                .query_pool
                .as_ref()
                .expect("query_pool must be configured")
                .handle();
            device.cmd_reset_query_pool(command_buffer, query_pool_handle, query_index, 1);

            record_the_wait_for_every_earlier_encode(device, command_buffer);

            // --- Build reference slot info structures ---
            let mut dpb_resource_infos: Vec<vk::VideoPictureResourceInfoKHR> = Vec::new();
            let mut ref_slot_infos: Vec<vk::VideoReferenceSlotInfoKHR> = Vec::new();

            for &ref_idx in &reference_slot_indices {
                let slot = &self.dpb_slots[ref_idx];
                dpb_resource_infos.push(
                    *vk::VideoPictureResourceInfoKHR::builder()
                        .coded_offset(vk::Offset2D { x: 0, y: 0 })
                        .coded_extent(vk::Extent2D {
                            width: aligned_w,
                            height: aligned_h,
                        })
                        .base_array_layer(0)
                        .image_view_binding(slot.view),
                );
            }

            for (i, &ref_idx) in reference_slot_indices.iter().enumerate() {
                ref_slot_infos.push(
                    *vk::VideoReferenceSlotInfoKHR::builder()
                        .slot_index(ref_idx as i32)
                        .picture_resource(&dpb_resource_infos[i]),
                );
            }

            // Setup slot resource (where the encoded picture will be stored in DPB)
            let setup_resource = vk::VideoPictureResourceInfoKHR::builder()
                .coded_offset(vk::Offset2D { x: 0, y: 0 })
                .coded_extent(vk::Extent2D {
                    width: aligned_w,
                    height: aligned_h,
                })
                .base_array_layer(0)
                .image_view_binding(self.dpb_slots[setup_slot_index].view);

            // --- Build codec-specific DPB slot info for setup and reference slots ---
            // The Vulkan Video spec requires each reference slot's pNext chain to
            // include the codec-specific DPB slot info structure.

            // Setup slot reference info (H.264)
            let h264_setup_ref_info_flags: vk::video::StdVideoEncodeH264ReferenceInfoFlags =
                std::mem::zeroed();
            let h264_setup_ref_info = vk::video::StdVideoEncodeH264ReferenceInfo {
                flags: h264_setup_ref_info_flags,
                primary_pic_type: match frame_type {
                    FrameType::Idr | FrameType::I => vk::video::STD_VIDEO_H264_PICTURE_TYPE_IDR,
                    FrameType::P => vk::video::STD_VIDEO_H264_PICTURE_TYPE_P,
                    FrameType::B => vk::video::STD_VIDEO_H264_PICTURE_TYPE_B,
                },
                FrameNum: h264_frame_num,
                PicOrderCnt: h264_poc,
                long_term_pic_num: 0,
                long_term_frame_idx: 0,
                temporal_id: 0,
            };
            let mut h264_setup_dpb_slot = vk::VideoEncodeH264DpbSlotInfoKHR::builder()
                .std_reference_info(&h264_setup_ref_info);

            // Setup slot reference info (H.265)
            // Populate with correct pic_type and POC for the current frame.
            let h265_setup_pic_type = match frame_type {
                FrameType::Idr => vk::video::STD_VIDEO_H265_PICTURE_TYPE_IDR,
                FrameType::I => vk::video::STD_VIDEO_H265_PICTURE_TYPE_I,
                FrameType::P => vk::video::STD_VIDEO_H265_PICTURE_TYPE_P,
                FrameType::B => vk::video::STD_VIDEO_H265_PICTURE_TYPE_B,
            };
            let h265_setup_ref_info_flags: vk::video::StdVideoEncodeH265ReferenceInfoFlags =
                std::mem::zeroed();
            let h265_setup_ref_info = vk::video::StdVideoEncodeH265ReferenceInfo {
                flags: h265_setup_ref_info_flags,
                pic_type: h265_setup_pic_type,
                PicOrderCntVal: h265_poc,
                TemporalId: 0,
            };
            let mut h265_setup_dpb_slot = vk::VideoEncodeH265DpbSlotInfoKHR::builder()
                .std_reference_info(&h265_setup_ref_info);

            if is_h265 {
                tracing::debug!(
                    setup_slot_index = setup_slot_index,
                    h265_poc = h265_poc,
                    pic_type = ?h265_setup_pic_type,
                    "H265 setup VkVideoReferenceSlotInfoKHR"
                );
            }

            let mut setup_slot = vk::VideoReferenceSlotInfoKHR::builder()
                .slot_index(setup_slot_index as i32)
                .picture_resource(&setup_resource);

            if self.codec_flag == vk::VideoCodecOperationFlagsKHR::ENCODE_H264 {
                setup_slot = setup_slot.push_next(&mut h264_setup_dpb_slot);
            } else if self.codec_flag == vk::VideoCodecOperationFlagsKHR::ENCODE_H265 {
                setup_slot = setup_slot.push_next(&mut h265_setup_dpb_slot);
            }

            // Build codec-specific DPB slot info for reference slots
            let mut h264_ref_dpb_infos: Vec<vk::video::StdVideoEncodeH264ReferenceInfo> =
                Vec::new();
            let mut h264_ref_dpb_slot_infos: Vec<vk::VideoEncodeH264DpbSlotInfoKHR> = Vec::new();
            let mut h265_ref_dpb_infos: Vec<vk::video::StdVideoEncodeH265ReferenceInfo> =
                Vec::new();
            let mut h265_ref_dpb_slot_infos: Vec<vk::VideoEncodeH265DpbSlotInfoKHR> = Vec::new();

            for &ref_idx in &reference_slot_indices {
                let slot = &self.dpb_slots[ref_idx];
                if self.codec_flag == vk::VideoCodecOperationFlagsKHR::ENCODE_H264 {
                    // Use DPB-provided reference info when available
                    let (ref_poc, ref_is_long_term, ref_long_term_idx) =
                        if let Some(ref enc) = self.h264_encoder {
                            if let Some(ref dpb) = enc.dpb264 {
                                let mut poc = 0i32;
                                let mut is_lt = false;
                                let mut lt_idx = -1i32;
                                dpb.fill_std_reference_info(
                                    ref_idx as u8,
                                    &mut poc,
                                    &mut is_lt,
                                    &mut lt_idx,
                                );
                                (poc, is_lt, lt_idx)
                            } else {
                                (slot.poc, false, -1i32)
                            }
                        } else {
                            (slot.poc, false, -1i32)
                        };
                    let ref_flags: vk::video::StdVideoEncodeH264ReferenceInfoFlags =
                        std::mem::zeroed();
                    h264_ref_dpb_infos.push(vk::video::StdVideoEncodeH264ReferenceInfo {
                        flags: ref_flags,
                        primary_pic_type: slot.pic_type,
                        FrameNum: slot.frame_num as u32,
                        PicOrderCnt: ref_poc,
                        long_term_pic_num: 0,
                        long_term_frame_idx: if ref_is_long_term {
                            ref_long_term_idx as u16
                        } else {
                            0
                        },
                        temporal_id: 0,
                    });
                } else if self.codec_flag == vk::VideoCodecOperationFlagsKHR::ENCODE_H265 {
                    // Use DPB-provided reference info when available
                    let (ref_poc, ref_tid) = if let Some(ref enc) = self.h265_encoder {
                        let mut poc = 0u32;
                        let mut tid = 0i32;
                        let mut _unused = false;
                        enc.dpb.fill_std_reference_info(
                            ref_idx as u8,
                            &mut poc,
                            &mut tid,
                            &mut _unused,
                        );
                        (poc as i32, tid)
                    } else {
                        (slot.poc, 0)
                    };
                    tracing::debug!(
                        ref_slot = ref_idx,
                        ref_poc = ref_poc,
                        ref_tid = ref_tid,
                        pic_type = ?slot.h265_pic_type,
                        "H265 reference DPB slot info"
                    );
                    let ref_flags: vk::video::StdVideoEncodeH265ReferenceInfoFlags =
                        std::mem::zeroed();
                    h265_ref_dpb_infos.push(vk::video::StdVideoEncodeH265ReferenceInfo {
                        flags: ref_flags,
                        pic_type: slot.h265_pic_type,
                        PicOrderCntVal: ref_poc,
                        TemporalId: ref_tid as u8,
                    });
                }
            }

            // Create DPB slot info wrappers (must be done after infos are stable in memory)
            if self.codec_flag == vk::VideoCodecOperationFlagsKHR::ENCODE_H264 {
                for info in &h264_ref_dpb_infos {
                    h264_ref_dpb_slot_infos.push(
                        *vk::VideoEncodeH264DpbSlotInfoKHR::builder().std_reference_info(info),
                    );
                }
            } else if self.codec_flag == vk::VideoCodecOperationFlagsKHR::ENCODE_H265 {
                for info in &h265_ref_dpb_infos {
                    h265_ref_dpb_slot_infos.push(
                        *vk::VideoEncodeH265DpbSlotInfoKHR::builder().std_reference_info(info),
                    );
                }
            }

            // Attach codec-specific pNext to reference slot infos via raw pointer
            if self.codec_flag == vk::VideoCodecOperationFlagsKHR::ENCODE_H264 {
                for (i, slot_info) in h264_ref_dpb_slot_infos.iter_mut().enumerate() {
                    ref_slot_infos[i].next = slot_info as *mut _ as *const std::ffi::c_void;
                }
            } else if self.codec_flag == vk::VideoCodecOperationFlagsKHR::ENCODE_H265 {
                for (i, slot_info) in h265_ref_dpb_slot_infos.iter_mut().enumerate() {
                    ref_slot_infos[i].next = slot_info as *mut _ as *const std::ffi::c_void;
                }
            }

            // All slots for BeginVideoCoding: must include all DPB picture resources
            // that will be used during the coding scope. The setup slot must always
            // be listed so its picture resource is "bound". For slots being activated
            // for the first time, use slot_index = -1 per the Vulkan spec.
            let mut all_slots: Vec<vk::VideoReferenceSlotInfoKHR> = Vec::new();

            // C++ reference ALWAYS uses -1 for the setup slot in BeginVideoCoding.
            // Using the real index for previously-used slots causes the driver to
            // associate the OLD picture with the slot, corrupting P→P reconstruction.
            let begin_setup_slot_index: i32 = -1;

            // We need a separate setup slot for BeginVideoCoding that may use -1.
            // The encode command's setup_reference_slot always uses the real index.
            let mut begin_setup_slot = *vk::VideoReferenceSlotInfoKHR::builder()
                .slot_index(begin_setup_slot_index)
                .picture_resource(&setup_resource);

            // Attach codec-specific pNext to the begin setup slot too
            let mut h264_begin_setup_dpb = *vk::VideoEncodeH264DpbSlotInfoKHR::builder()
                .std_reference_info(&h264_setup_ref_info);
            let mut h265_begin_setup_dpb = *vk::VideoEncodeH265DpbSlotInfoKHR::builder()
                .std_reference_info(&h265_setup_ref_info);

            if self.codec_flag == vk::VideoCodecOperationFlagsKHR::ENCODE_H264 {
                begin_setup_slot.next =
                    &mut h264_begin_setup_dpb as *mut _ as *const std::ffi::c_void;
            } else if self.codec_flag == vk::VideoCodecOperationFlagsKHR::ENCODE_H265 {
                begin_setup_slot.next =
                    &mut h265_begin_setup_dpb as *mut _ as *const std::ffi::c_void;
            }

            all_slots.push(begin_setup_slot);
            all_slots.extend_from_slice(&ref_slot_infos);

            if is_h265 {
                tracing::debug!(
                    total_slots = all_slots.len(),
                    begin_setup_slot_index = begin_setup_slot_index,
                    ref_slot_count = ref_slot_infos.len(),
                    "H265 BeginVideoCoding all_slots"
                );
                for (i, slot) in all_slots.iter().enumerate() {
                    tracing::debug!(idx = i, slot_index = slot.slot_index, "  all_slots entry");
                }
            }

            // --- Rate control info for BeginVideoCoding ---
            // Per Vulkan spec: if the rate control mode is not DEFAULT, the
            // VkVideoEncodeRateControlInfoKHR must be included in the pNext chain
            // of VkVideoBeginCodingInfoKHR for every coding scope.
            let rc_mode = config.rate_control.mode.to_vk_flags();

            // NVIDIA refuses a rate control layer at vkEndCommandBuffer, with
            // ERROR_INITIALIZATION_FAILED, unless the codec's own layer info is
            // chained into it, even with every field left at zero; H.264 and
            // H.265 alike.
            let mut h264_rate_control_layer = vk::VideoEncodeH264RateControlLayerInfoKHR::default();
            let mut h265_rate_control_layer = vk::VideoEncodeH265RateControlLayerInfoKHR::default();
            let mut rate_control_layer = vk::VideoEncodeRateControlLayerInfoKHR::builder()
                .average_bitrate(config.rate_control.average_bitrate as u64)
                .max_bitrate(config.rate_control.max_bitrate as u64)
                .frame_rate_numerator(config.framerate_numerator)
                .frame_rate_denominator(config.framerate_denominator);
            if is_h264 {
                rate_control_layer = rate_control_layer.push_next(&mut h264_rate_control_layer);
            } else if is_h265 {
                rate_control_layer = rate_control_layer.push_next(&mut h265_rate_control_layer);
            }

            // Per Vulkan spec: when rate_control_mode is DEFAULT or DISABLED (CQP),
            // layerCount must be 0. Only include layers for CBR/VBR modes.
            let needs_layers = config.rate_control.has_a_bitrate();

            // The spec requires every later begin to carry the same H.265 rate
            // control as the session was configured with.
            let mut h265_rate_control_info = h265_rate_control_of_the_gop(&self.gop);
            let carries_h265_rate_control = is_h265 && needs_layers;

            let mut rate_control_info =
                vk::VideoEncodeRateControlInfoKHR::builder().rate_control_mode(rc_mode);

            if needs_layers {
                rate_control_info = rate_control_info
                    .layers(std::slice::from_ref(&rate_control_layer))
                    .virtual_buffer_size_in_ms(config.rate_control.virtual_buffer_ms)
                    .initial_virtual_buffer_size_in_ms(
                        config.rate_control.initial_virtual_buffer_ms,
                    );
            }

            // Until the GPU has run a reset, every frame records it again.
            let resets_the_session = !self.session_initialized;

            // --- vkCmdBeginVideoCodingKHR ---
            let mut begin_coding_info = vk::VideoBeginCodingInfoKHR::builder()
                .video_session(self.video_session)
                .video_session_parameters(self.session_params)
                .reference_slots(&all_slots);

            // Per Vulkan spec: the rate control info in BeginVideoCoding must match
            // the currently configured device state. Before the reset the session
            // is in DEFAULT mode (we change it via ControlVideoCoding below), so we
            // must NOT include rate control in Begin. Once it has run, include
            // it to match the configured state.
            if !resets_the_session && config.rate_control.mode != RateControlMode::Default {
                begin_coding_info = begin_coding_info.push_next(&mut rate_control_info);
                if carries_h265_rate_control {
                    begin_coding_info = begin_coding_info.push_next(&mut h265_rate_control_info);
                }
            }

            let times_on_the_encode_queue =
                &self.the_encodes_in_flight()?.times_on_the_encode_queue;
            times_on_the_encode_queue.record_a_picture_begins(command_buffer, query_index);
            device.cmd_begin_video_coding_khr(command_buffer, &begin_coding_info);

            // --- vkCmdControlVideoCodingKHR (reset + rate control) ---
            if resets_the_session {
                let mut control_flags = vk::VideoCodingControlFlagsKHR::RESET;
                if config.rate_control.mode != RateControlMode::Default {
                    control_flags |= vk::VideoCodingControlFlagsKHR::ENCODE_RATE_CONTROL;
                }
                if self.effective_quality_level > 0 {
                    control_flags |= vk::VideoCodingControlFlagsKHR::ENCODE_QUALITY_LEVEL;
                }

                let mut quality_level_info;
                let mut control_info = vk::VideoCodingControlInfoKHR::builder()
                    .flags(control_flags)
                    .push_next(&mut rate_control_info);
                if carries_h265_rate_control {
                    control_info = control_info.push_next(&mut h265_rate_control_info);
                }

                if self.effective_quality_level > 0 {
                    quality_level_info = vk::VideoEncodeQualityLevelInfoKHR::builder()
                        .quality_level(self.effective_quality_level);
                    control_info = control_info.push_next(&mut quality_level_info);
                }

                device.cmd_control_video_coding_khr(command_buffer, &control_info);
            }

            // --- Source picture resource (caller's image) ---
            let src_resource = vk::VideoPictureResourceInfoKHR::builder()
                .coded_offset(vk::Offset2D { x: 0, y: 0 })
                .coded_extent(vk::Extent2D {
                    width: aligned_w,
                    height: aligned_h,
                })
                .base_array_layer(0)
                .image_view_binding(source_view);

            // --- Build codec-specific encode info ---
            // All StdVideo* structs must outlive the encode command, so declare them
            // here and conditionally populate below.
            let h264_slice_header;
            let h264_ref_lists;
            let h264_nalu_slice;
            let h264_std_pic_info;
            let mut h264_pic_info;

            let h265_slice_header;
            let h265_ref_lists;
            let h265_nalu_slice;
            let h265_std_pic_info;
            let mut h265_pic_info;
            let h265_short_term_ref_pic_set;

            let mut encode_info = vk::VideoEncodeInfoKHR::builder()
                .dst_buffer(bitstream_buffer)
                .dst_buffer_offset(0)
                .dst_buffer_range(bitstream_buffer_size)
                .src_picture_resource(src_resource)
                .setup_reference_slot(&setup_slot)
                .reference_slots(&ref_slot_infos);

            if self.codec_flag == vk::VideoCodecOperationFlagsKHR::ENCODE_H264 {
                let primary_pic_type = match frame_type {
                    FrameType::Idr | FrameType::I => vk::video::STD_VIDEO_H264_PICTURE_TYPE_IDR,
                    FrameType::P => vk::video::STD_VIDEO_H264_PICTURE_TYPE_P,
                    FrameType::B => vk::video::STD_VIDEO_H264_PICTURE_TYPE_B,
                };

                // H.264 slice type matching the frame type
                let h264_slice_type = match frame_type {
                    FrameType::Idr | FrameType::I => vk::video::STD_VIDEO_H264_SLICE_TYPE_I,
                    FrameType::P => vk::video::STD_VIDEO_H264_SLICE_TYPE_P,
                    FrameType::B => vk::video::STD_VIDEO_H264_SLICE_TYPE_B,
                };

                // Build StdVideoEncodeH264SliceHeader (required by spec)
                let mut slice_hdr_flags: vk::video::StdVideoEncodeH264SliceHeaderFlags =
                    std::mem::zeroed();
                // Signal the reference index override in the slice header so the
                // decoder knows how many references are active. Without this, the
                // decoder falls back to the PPS default (1 ref) which causes a
                // CABAC context mismatch when the encoder uses multiple references.
                if frame_type == FrameType::P || frame_type == FrameType::B {
                    slice_hdr_flags.set_num_ref_idx_active_override_flag(1);
                }
                h264_slice_header = vk::video::StdVideoEncodeH264SliceHeader {
                    flags: slice_hdr_flags,
                    first_mb_in_slice: 0,
                    slice_type: h264_slice_type,
                    slice_alpha_c0_offset_div2: 0,
                    slice_beta_offset_div2: 0,
                    slice_qp_delta: 0,
                    reserved1: 0,
                    cabac_init_idc: vk::video::STD_VIDEO_H264_CABAC_INIT_IDC_0,
                    disable_deblocking_filter_idc:
                        vk::video::STD_VIDEO_H264_DISABLE_DEBLOCKING_FILTER_IDC_DISABLED,
                    pWeightTable: ptr::null(),
                };

                // Build reference lists for P/B frames
                let mut std_flags: vk::video::StdVideoEncodeH264PictureInfoFlags =
                    std::mem::zeroed();
                std_flags.set_IdrPicFlag(if is_idr { 1 } else { 0 });
                std_flags.set_is_reference(if frame_type != FrameType::B { 1 } else { 0 });

                let ref_lists_ptr = if !reference_slot_indices.is_empty() {
                    // Build RefPicList0 (backward refs) and RefPicList1 (forward refs).
                    // For P-frames only L0 is used; for B-frames both L0 and L1.
                    // Use the DPB-sorted lists when available, fall back to
                    // reference_slot_indices for the legacy path.
                    let mut ref_pic_list0 = [0xffu8; 32];
                    let mut ref_pic_list1 = [0xffu8; 32];

                    // RefPicList0/1 entries must only reference slots that are
                    // present in reference_slot_indices (i.e. have a matching
                    // VkVideoReferenceSlotInfoKHR). The setup slot was excluded
                    // from reference_slot_indices to prevent read/write conflicts,
                    // so it must also be excluded from the ref pic lists.
                    if !h264_ref_slot_list.is_empty() {
                        let mut j = 0;
                        for &slot_idx in &h264_ref_slot_list {
                            if (slot_idx as usize) != setup_slot_index && j < 32 {
                                ref_pic_list0[j] = slot_idx;
                                j += 1;
                            }
                        }
                    } else {
                        for (i, &ref_idx) in reference_slot_indices.iter().enumerate() {
                            if i < 32 {
                                ref_pic_list0[i] = ref_idx as u8;
                            }
                        }
                    }

                    let l1_count = if frame_type == FrameType::B {
                        let mut j = 0;
                        for &slot_idx in &h264_ref_slot_list_l1 {
                            if (slot_idx as usize) != setup_slot_index && j < 32 {
                                ref_pic_list1[j] = slot_idx;
                                j += 1;
                            }
                        }
                        j
                    } else {
                        0
                    };

                    // L0 count must match the filtered list, not the raw DPB list
                    let l0_count = reference_slot_indices.len();

                    let ref_lists_flags: vk::video::StdVideoEncodeH264ReferenceListsInfoFlags =
                        std::mem::zeroed();
                    h264_ref_lists = vk::video::StdVideoEncodeH264ReferenceListsInfo {
                        flags: ref_lists_flags,
                        num_ref_idx_l0_active_minus1: (l0_count as u8).saturating_sub(1),
                        num_ref_idx_l1_active_minus1: if l1_count > 0 {
                            (l1_count as u8).saturating_sub(1)
                        } else {
                            0
                        },
                        RefPicList0: ref_pic_list0,
                        RefPicList1: ref_pic_list1,
                        refList0ModOpCount: 0,
                        refList1ModOpCount: 0,
                        refPicMarkingOpCount: 0,
                        reserved1: [0; 7],
                        pRefList0ModOperations: ptr::null(),
                        pRefList1ModOperations: ptr::null(),
                        pRefPicMarkingOperations: ptr::null(),
                    };
                    &h264_ref_lists as *const _
                } else {
                    // IDR/I frames: no reference lists needed
                    ptr::null()
                };

                h264_std_pic_info = vk::video::StdVideoEncodeH264PictureInfo {
                    flags: std_flags,
                    seq_parameter_set_id: 0,
                    pic_parameter_set_id: 0,
                    idr_pic_id: if is_idr {
                        self.h264_encoder
                            .as_ref()
                            .map(|e| e.idr_pic_id)
                            .unwrap_or(0)
                    } else {
                        0
                    },
                    primary_pic_type,
                    frame_num: h264_frame_num,
                    PicOrderCnt: h264_poc,
                    temporal_id: 0,
                    reserved1: [0; 3],
                    pRefLists: ref_lists_ptr,
                };

                let qp = if config.rate_control.mode == RateControlMode::Cqp {
                    match frame_type {
                        FrameType::Idr | FrameType::I => config.const_qp_intra,
                        FrameType::P => config.const_qp_inter_p,
                        FrameType::B => config.const_qp_inter_b,
                    }
                } else {
                    0
                };

                h264_nalu_slice = vk::VideoEncodeH264NaluSliceInfoKHR::builder()
                    .constant_qp(qp)
                    .std_slice_header(&h264_slice_header);

                h264_pic_info = vk::VideoEncodeH264PictureInfoKHR::builder()
                    .nalu_slice_entries(std::slice::from_ref(&h264_nalu_slice))
                    .std_picture_info(&h264_std_pic_info);

                encode_info = encode_info.push_next(&mut h264_pic_info);
            } else if self.codec_flag == vk::VideoCodecOperationFlagsKHR::ENCODE_H265 {
                let pic_type = match frame_type {
                    FrameType::Idr => vk::video::STD_VIDEO_H265_PICTURE_TYPE_IDR,
                    FrameType::I => vk::video::STD_VIDEO_H265_PICTURE_TYPE_I,
                    FrameType::P => vk::video::STD_VIDEO_H265_PICTURE_TYPE_P,
                    FrameType::B => vk::video::STD_VIDEO_H265_PICTURE_TYPE_B,
                };

                // H.265 slice type
                let h265_slice_type = match frame_type {
                    FrameType::Idr | FrameType::I => vk::video::STD_VIDEO_H265_SLICE_TYPE_I,
                    FrameType::P => vk::video::STD_VIDEO_H265_SLICE_TYPE_P,
                    FrameType::B => vk::video::STD_VIDEO_H265_SLICE_TYPE_B,
                };

                // Build StdVideoEncodeH265SliceSegmentHeader
                let mut slice_seg_hdr_flags: vk::video::StdVideoEncodeH265SliceSegmentHeaderFlags =
                    std::mem::zeroed();
                slice_seg_hdr_flags.set_first_slice_segment_in_pic_flag(1);
                slice_seg_hdr_flags.set_slice_loop_filter_across_slices_enabled_flag(1);
                slice_seg_hdr_flags.set_slice_sao_luma_flag(1);
                slice_seg_hdr_flags.set_slice_sao_chroma_flag(1);
                slice_seg_hdr_flags.set_cu_chroma_qp_offset_enabled_flag(1);
                slice_seg_hdr_flags.set_deblocking_filter_override_flag(1);
                if frame_type == FrameType::P || frame_type == FrameType::B {
                    slice_seg_hdr_flags.set_num_ref_idx_active_override_flag(1);
                }
                tracing::debug!(
                    slice_type = ?h265_slice_type,
                    first_slice_segment_in_pic = true,
                    slice_sao_luma = true,
                    slice_sao_chroma = true,
                    num_ref_idx_active_override = (frame_type == FrameType::P || frame_type == FrameType::B),
                    "H265 StdVideoEncodeH265SliceSegmentHeader"
                );
                h265_slice_header = vk::video::StdVideoEncodeH265SliceSegmentHeader {
                    flags: slice_seg_hdr_flags,
                    slice_type: h265_slice_type,
                    slice_segment_address: 0,
                    collocated_ref_idx: 0,
                    MaxNumMergeCand: 5,
                    slice_cb_qp_offset: 0,
                    slice_cr_qp_offset: 0,
                    slice_beta_offset_div2: 0,
                    slice_tc_offset_div2: 0,
                    slice_act_y_qp_offset: 0,
                    slice_act_cb_qp_offset: 0,
                    slice_act_cr_qp_offset: 0,
                    slice_qp_delta: 0,
                    reserved1: 0,
                    pWeightTable: ptr::null(),
                };

                let mut std_flags: vk::video::StdVideoEncodeH265PictureInfoFlags =
                    std::mem::zeroed();
                std_flags.set_is_reference(if frame_type != FrameType::B { 1 } else { 0 });
                std_flags.set_IrapPicFlag(if is_idr || frame_type == FrameType::I {
                    1
                } else {
                    0
                });
                std_flags.set_pic_output_flag(1);
                if matches!(frame_type, FrameType::P | FrameType::B) {
                    std_flags.set_slice_temporal_mvp_enabled_flag(u32::from(
                        config.h265_coding_tools.temporal_motion_vector_prediction,
                    ));
                }
                // Signal no_output_of_prior_pics on non-first IDR frames (C++ reference behavior).
                if is_idr && self.frame_count > 0 {
                    std_flags.set_no_output_of_prior_pics_flag(1);
                }

                // Build reference lists from the DPB pipeline results.
                // setup_reference_picture_list_lx() already built RefPicList0/1.
                let ref_lists_ptr: *const vk::video::StdVideoEncodeH265ReferenceListsInfo =
                    if let Some(ref rl) = h265_ref_list_result {
                        let mut ref_pic_list0 = [NO_REFERENCE_PICTURE_H265; 15];
                        let mut ref_pic_list1 = [NO_REFERENCE_PICTURE_H265; 15];
                        let mut list_entry_l0 = [0u8; 15];
                        let mut list_entry_l1 = [0u8; 15];

                        for i in 0..MAX_NUM_LIST_REF_H265 {
                            ref_pic_list0[i] = rl.ref_pic_list0[i];
                            ref_pic_list1[i] = rl.ref_pic_list1[i];
                            list_entry_l0[i] = i as u8;
                            list_entry_l1[i] = i as u8;
                        }

                        tracing::debug!(
                            num_ref_idx_l0_active_minus1 = rl.num_ref_idx_l0_active_minus1,
                            num_ref_idx_l1_active_minus1 = rl.num_ref_idx_l1_active_minus1,
                            "H265 StdVideoEncodeH265ReferenceListsInfo"
                        );
                        for i in 0..=rl.num_ref_idx_l0_active_minus1 as usize {
                            tracing::debug!(
                                idx = i,
                                ref_pic_list0 = ref_pic_list0[i],
                                list_entry_l0 = list_entry_l0[i],
                                "  RefPicList0 entry in encode command"
                            );
                        }

                        let ref_lists_flags: vk::video::StdVideoEncodeH265ReferenceListsInfoFlags =
                            std::mem::zeroed();
                        h265_ref_lists = vk::video::StdVideoEncodeH265ReferenceListsInfo {
                            flags: ref_lists_flags,
                            num_ref_idx_l0_active_minus1: rl.num_ref_idx_l0_active_minus1,
                            num_ref_idx_l1_active_minus1: rl.num_ref_idx_l1_active_minus1,
                            RefPicList0: ref_pic_list0,
                            RefPicList1: ref_pic_list1,
                            list_entry_l0,
                            list_entry_l1,
                        };
                        &h265_ref_lists as *const _
                    } else {
                        tracing::debug!("H265 no reference lists (IDR/I frame)");
                        ptr::null()
                    };

                // Build the Vulkan StdVideoH265ShortTermRefPicSet from the DPB
                // pipeline's InitializeRpsResult.
                if let Some(ref rps_res) = h265_rps_result {
                    let rps = &rps_res.short_term_ref_pic_set;
                    let mut strps_flags: vk::video::StdVideoH265ShortTermRefPicSetFlags =
                        std::mem::zeroed();
                    if rps.inter_ref_pic_set_prediction_flag {
                        strps_flags.set_inter_ref_pic_set_prediction_flag(1);
                    }

                    tracing::debug!(
                        num_negative_pics = rps.num_negative_pics,
                        num_positive_pics = rps.num_positive_pics,
                        used_by_curr_pic_s0_flag = rps.used_by_curr_pic_s0_flag,
                        used_by_curr_pic_s1_flag = rps.used_by_curr_pic_s1_flag,
                        inter_ref_pic_set_prediction_flag = rps.inter_ref_pic_set_prediction_flag,
                        "H265 StdVideoH265ShortTermRefPicSet"
                    );
                    for i in 0..rps.num_negative_pics as usize {
                        tracing::debug!(
                            idx = i,
                            delta_poc_s0_minus1 = rps.delta_poc_s0_minus1[i],
                            used = (rps.used_by_curr_pic_s0_flag >> i) & 1,
                            "  STRPS negative delta (Vulkan struct)"
                        );
                    }

                    h265_short_term_ref_pic_set = vk::video::StdVideoH265ShortTermRefPicSet {
                        flags: strps_flags,
                        delta_idx_minus1: 0,
                        use_delta_flag: 0,
                        abs_delta_rps_minus1: 0,
                        used_by_curr_pic_flag: 0,
                        used_by_curr_pic_s0_flag: rps.used_by_curr_pic_s0_flag,
                        used_by_curr_pic_s1_flag: rps.used_by_curr_pic_s1_flag,
                        reserved1: 0,
                        reserved2: 0,
                        reserved3: 0,
                        num_negative_pics: rps.num_negative_pics,
                        num_positive_pics: rps.num_positive_pics,
                        delta_poc_s0_minus1: rps.delta_poc_s0_minus1,
                        delta_poc_s1_minus1: rps.delta_poc_s1_minus1,
                    };

                    // Set SPS flag and index from DPB pipeline
                    if rps_res.short_term_ref_pic_set_sps_flag {
                        std_flags.set_short_term_ref_pic_set_sps_flag(1);
                    }
                } else {
                    h265_short_term_ref_pic_set =
                        std::mem::zeroed::<vk::video::StdVideoH265ShortTermRefPicSet>();
                }

                let short_term_ref_pic_set_idx = h265_rps_result
                    .as_ref()
                    .map(|r| r.short_term_ref_pic_set_idx)
                    .unwrap_or(0);

                tracing::debug!(
                    pic_type = ?pic_type,
                    PicOrderCntVal = h265_poc,
                    short_term_ref_pic_set_sps_flag = std_flags.short_term_ref_pic_set_sps_flag(),
                    short_term_ref_pic_set_idx = short_term_ref_pic_set_idx,
                    is_reference = std_flags.is_reference(),
                    IrapPicFlag = std_flags.IrapPicFlag(),
                    pic_output_flag = std_flags.pic_output_flag(),
                    no_output_of_prior_pics_flag = std_flags.no_output_of_prior_pics_flag(),
                    has_ref_lists = h265_ref_list_result.is_some(),
                    "H265 StdVideoEncodeH265PictureInfo"
                );

                h265_std_pic_info = vk::video::StdVideoEncodeH265PictureInfo {
                    flags: std_flags,
                    pic_type,
                    sps_video_parameter_set_id: 0,
                    pps_seq_parameter_set_id: 0,
                    pps_pic_parameter_set_id: 0,
                    short_term_ref_pic_set_idx,
                    PicOrderCntVal: h265_poc,
                    TemporalId: 0,
                    reserved1: [0; 7],
                    pRefLists: ref_lists_ptr,
                    pShortTermRefPicSet: &h265_short_term_ref_pic_set,
                    pLongTermRefPics: ptr::null(),
                };

                let qp = if config.rate_control.mode == RateControlMode::Cqp {
                    match frame_type {
                        FrameType::Idr | FrameType::I => config.const_qp_intra,
                        FrameType::P => config.const_qp_inter_p,
                        FrameType::B => config.const_qp_inter_b,
                    }
                } else {
                    0
                };

                h265_nalu_slice = vk::VideoEncodeH265NaluSliceSegmentInfoKHR::builder()
                    .constant_qp(qp)
                    .std_slice_segment_header(&h265_slice_header);

                h265_pic_info = vk::VideoEncodeH265PictureInfoKHR::builder()
                    .nalu_slice_segment_entries(std::slice::from_ref(&h265_nalu_slice))
                    .std_picture_info(&h265_std_pic_info);

                encode_info = encode_info.push_next(&mut h265_pic_info);
            }

            // --- Begin query ---
            device.cmd_begin_query(
                command_buffer,
                query_pool_handle,
                query_index,
                vk::QueryControlFlags::empty(),
            );

            // --- vkCmdEncodeVideoKHR ---
            device.cmd_encode_video_khr(command_buffer, &encode_info);

            // --- End query ---
            device.cmd_end_query(command_buffer, query_pool_handle, query_index);

            // --- vkCmdEndVideoCodingKHR ---
            let end_coding_info = vk::VideoEndCodingInfoKHR::default();
            device.cmd_end_video_coding_khr(command_buffer, &end_coding_info);
            times_on_the_encode_queue.record_a_picture_is_done(command_buffer, query_index);

            record_the_bitstream_handed_to_the_host(device, command_buffer, bitstream_buffer);

            // --- End command buffer ---
            device.end_command_buffer(command_buffer)?;

            // --- Submit to queue: wait for the source's write on the GPU, and
            // signal the slot's value once the encode completes ---
            self.unless_a_test_refuses_this_encode_queue_submit()?;
            submit_the_encode(
                self.codec_device.as_ref(),
                self.encode_queue,
                Some(command_buffer),
                source_written_on_the_gpu,
                encoded,
            )?;
            if resets_the_session {
                self.session_initialized = true;
            }
            if is_h265 {
                tracing::debug!(
                    frame_count = self.frame_count,
                    frame_type = frame_type.name(),
                    poc = h265_poc,
                    setup_slot = setup_slot_index,
                    ref_count = reference_slot_indices.len(),
                    "H265 encode_frame SUBMITTED"
                );
            }

            self.record_the_coded_frame(CodedFrame {
                frame_type,
                setup_slot_index,
                is_reference,
                is_h264,
                is_h265,
                h264_frame_num,
                h264_poc,
                h265_poc,
            });

            let submission = self.the_next_submission();
            self.the_encodes_in_flight_mut()?.submitted(
                EncodeInFlight {
                    submission,
                    slot_index: slot.slot_index,
                    done_on_the_gpu: encoded,
                    frame_type,
                    display_pts,
                    timestamp_ns,
                    handed_out: false,
                    predicts_from_a_frame_not_encoded: None,
                    _source_kept: source_kept,
                },
                slot.encoded_value,
            );
            Ok(submission)
        }
    }

    /// Name the next frame handed to the encoder.
    pub(crate) fn the_next_submission(&mut self) -> EncodeSubmission {
        let submission = EncodeSubmission {
            number: self.submissions_handed,
        };
        self.submissions_handed += 1;
        submission
    }
}

/// The group of pictures `gop` codes, as the H.265 rate controller plans its bits over it: each
/// P picture predicts from the one before it.
fn h265_rate_control_of_the_gop(
    gop: &VkVideoGopStructure,
) -> vk::VideoEncodeH265RateControlInfoKHR {
    let mut flags = vk::VideoEncodeH265RateControlFlagsKHR::empty();
    if gop.gop_frame_count() > 0 {
        flags |= vk::VideoEncodeH265RateControlFlagsKHR::REGULAR_GOP
            | vk::VideoEncodeH265RateControlFlagsKHR::REFERENCE_PATTERN_FLAT;
    }
    *vk::VideoEncodeH265RateControlInfoKHR::builder()
        .flags(flags)
        .gop_frame_count(gop.gop_frame_count())
        .idr_period(gop.idr_period())
        .consecutive_b_frame_count(u32::from(gop.consecutive_b_frame_count()))
        .sub_layer_count(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encode::{Codec, SimpleEncoderConfig};

    #[test]
    fn the_h265_rate_controller_is_told_the_gop_the_stream_is_coded_in() {
        for idr_interval_secs in [1, 2, 10] {
            let gop = SimpleEncoderConfig {
                width: 1920,
                height: 1080,
                fps: 60,
                codec: Codec::H265,
                bitrate_bps: Some(12_000_000),
                idr_interval_secs,
                ..Default::default()
            }
            .to_gop_structure();
            let told = h265_rate_control_of_the_gop(&gop);
            assert_eq!(
                told.flags,
                vk::VideoEncodeH265RateControlFlagsKHR::REGULAR_GOP
                    | vk::VideoEncodeH265RateControlFlagsKHR::REFERENCE_PATTERN_FLAT
            );
            assert_eq!(told.gop_frame_count, u32::from(gop.gop_frame_count()));
            assert_eq!(told.idr_period, idr_interval_secs * 60);
            assert!(told.idr_period >= told.gop_frame_count);
            assert_eq!(told.consecutive_b_frame_count, 0);
            assert_eq!(told.sub_layer_count, 1);
        }
    }
}
