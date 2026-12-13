// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The samples a decoded picture is made of — the bit depth its SPS states —
//! and the video session, DPB and exported buffers that hold them: NV12 for
//! 8-bit 4:2:0, P010 for 10-bit 4:2:0. A stream whose SPS states another
//! bit depth than the session decodes gets a session of its own before its
//! first picture.

use tracing::info;
use vulkanalia::vk;

use super::{DecodedPictureDelivery, SimpleDecoder};
use crate::VideoError;
use crate::vk_video_decoder::vk_video_decoder::{VkParserDetectedVideoFormat, VkVideoDecoder};

/// What this decoder decodes, for the refusal of what it does not.
const DECODED_SAMPLE_FORMATS: &str = "this decoder decodes 4:2:0 at 8 bits (H.264, H.265) or 10 bits (H.265), with luma and \
     chroma at one bit depth";

/// The `chroma_format_idc` an SPS states 4:2:0 with, the one chroma format
/// this decoder decodes.
const CHROMA_FORMAT_IDC_420: u32 = 1;

/// A decoded picture's samples: two-plane 4:2:0, at the bit depth its SPS
/// states.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DecodedPictureSampleFormat {
    /// 8-bit samples, a byte each: NV12.
    #[default]
    EightBitNv12,
    /// 10-bit samples, each in the high bits of a little-endian 16-bit
    /// word: P010.
    TenBitP010,
}

impl DecodedPictureSampleFormat {
    /// The sample format an SPS's `chroma_format_idc` and bit depths state,
    /// refused by name when this decoder does not decode it.
    pub fn of_sequence_parameter_set(
        codec: crate::encode::Codec,
        chroma_format_idc: u32,
        bit_depth_luma_minus8: u32,
        bit_depth_chroma_minus8: u32,
    ) -> Result<Self, VideoError> {
        let refusal = || VideoError::ProjectSampleFormatNotDecoded {
            codec: codec.name(),
            chroma_format_idc,
            bit_depth_luma: bit_depth_luma_minus8.saturating_add(8),
            bit_depth_chroma: bit_depth_chroma_minus8.saturating_add(8),
            decoded_here: DECODED_SAMPLE_FORMATS,
        };
        if chroma_format_idc != CHROMA_FORMAT_IDC_420
            || bit_depth_luma_minus8 != bit_depth_chroma_minus8
        {
            return Err(refusal());
        }
        match (codec, bit_depth_luma_minus8) {
            (_, 0) => Ok(Self::EightBitNv12),
            (crate::encode::Codec::H265, 2) => Ok(Self::TenBitP010),
            _ => Err(refusal()),
        }
    }

    /// The bits each sample carries.
    pub const fn bit_depth(self) -> u32 {
        match self {
            Self::EightBitNv12 => 8,
            Self::TenBitP010 => 10,
        }
    }

    /// The bytes each sample fills in the DPB and in an exported buffer.
    pub const fn bytes_per_sample(self) -> u64 {
        match self {
            Self::EightBitNv12 => 1,
            Self::TenBitP010 => 2,
        }
    }

    /// The two-plane format the video session's pictures and DPB hold.
    pub const fn vk_format(self) -> vk::Format {
        match self {
            Self::EightBitNv12 => vk::Format::G8_B8R8_2PLANE_420_UNORM,
            Self::TenBitP010 => vk::Format::G10X6_B10X6R10X6_2PLANE_420_UNORM_3PACK16,
        }
    }

    /// The luma and chroma bit depth the video profile states.
    pub const fn vk_component_bit_depth(self) -> vk::VideoComponentBitDepthFlagsKHR {
        match self {
            Self::EightBitNv12 => vk::VideoComponentBitDepthFlagsKHR::_8,
            Self::TenBitP010 => vk::VideoComponentBitDepthFlagsKHR::_10,
        }
    }

    /// The H.265 profile a session decoding these samples is created for.
    pub const fn h265_profile_idc(self) -> vk::video::StdVideoH265ProfileIdc {
        match self {
            Self::EightBitNv12 => vk::video::STD_VIDEO_H265_PROFILE_IDC_MAIN,
            Self::TenBitP010 => vk::video::STD_VIDEO_H265_PROFILE_IDC_MAIN_10,
        }
    }

    /// The decode profile a session for `codec_operation` decoding these
    /// samples is created with, for a refusal to name.
    pub fn decode_profile_name(
        self,
        codec_operation: vk::VideoCodecOperationFlagsKHR,
    ) -> &'static str {
        const DECODE_H264: vk::VideoCodecOperationFlagsKHR =
            vk::VideoCodecOperationFlagsKHR::DECODE_H264;
        const DECODE_H265: vk::VideoCodecOperationFlagsKHR =
            vk::VideoCodecOperationFlagsKHR::DECODE_H265;
        match (codec_operation, self) {
            (DECODE_H265, Self::TenBitP010) => "H.265 Main10 4:2:0 10-bit decode",
            (DECODE_H265, Self::EightBitNv12) => "H.265 Main 4:2:0 8-bit decode",
            (DECODE_H264, Self::TenBitP010) => "H.264 4:2:0 10-bit decode",
            (DECODE_H264, Self::EightBitNv12) => "H.264 High 4:2:0 8-bit decode",
            _ => "a decode profile of another codec",
        }
    }

    /// The bytes a tightly packed picture of the coded extent fills: the Y
    /// plane then the CbCr plane, each row `coded_width` samples.
    pub fn picture_byte_size(self, coded_width: u32, coded_height: u32) -> u64 {
        let luma_plane_byte_size =
            u64::from(coded_width) * u64::from(coded_height) * self.bytes_per_sample();
        luma_plane_byte_size + luma_plane_byte_size / 2
    }

    /// Where the display window whose top-left is `(origin_x, origin_y)`
    /// starts in each plane of a tightly packed coded picture, and each
    /// plane's row stride — the origin rounded down to the chroma plane's
    /// 2×2 subsampling.
    pub fn display_window_plane_offsets_and_strides(
        self,
        coded_width: u32,
        coded_height: u32,
        origin_x: u32,
        origin_y: u32,
    ) -> ([u64; 2], [u64; 2]) {
        let bytes_per_sample = self.bytes_per_sample();
        let row_bytes = u64::from(coded_width) * bytes_per_sample;
        let luma_plane_byte_size = row_bytes * u64::from(coded_height);
        let origin_x_bytes = u64::from(origin_x & !1) * bytes_per_sample;
        let origin_y = u64::from(origin_y & !1);
        (
            [
                origin_y * row_bytes + origin_x_bytes,
                luma_plane_byte_size + (origin_y / 2) * row_bytes + origin_x_bytes,
            ],
            [row_bytes, row_bytes],
        )
    }
}

impl SimpleDecoder {
    /// Take on the sample format the SPS just parsed states. A session that
    /// decodes another bit depth — one pre-created at setup before any SPS,
    /// or the last stream's — is torn down, so the session configured next
    /// decodes this one.
    pub(super) fn adopt_the_sps_sample_format(
        &mut self,
        sample_format: DecodedPictureSampleFormat,
    ) -> Result<(), VideoError> {
        if sample_format != DecodedPictureSampleFormat::EightBitNv12
            && self.config.decoded_picture_delivery == DecodedPictureDelivery::ReadBackRgba
        {
            return Err(VideoError::ProjectSampleFormatNotDecoded {
                codec: self.config.codec.name(),
                chroma_format_idc: CHROMA_FORMAT_IDC_420,
                bit_depth_luma: sample_format.bit_depth(),
                bit_depth_chroma: sample_format.bit_depth(),
                decoded_here: "the RGBA readback converts 8-bit pictures; a 10-bit stream is \
                               decoded into exported or read-back P010",
            });
        }
        self.decoded_picture_sample_format = sample_format;
        let held_sample_format = self
            .vk_decoder
            .as_ref()
            .map(VkVideoDecoder::decoded_picture_sample_format);
        if held_sample_format.is_none_or(|held| held == sample_format) {
            return Ok(());
        }
        info!(
            held_bit_depth = held_sample_format.map(DecodedPictureSampleFormat::bit_depth),
            project_bit_depth = sample_format.bit_depth(),
            "the stream's SPS states another bit depth than the video session decodes; \
             recreating the session for it"
        );
        // Dropping the decoder waits for the device to idle, so no decode
        // still writes the DPB or a buffer a pending picture was copied into.
        self.vk_decoder = None;
        self.session_configured = false;
        self.dpb_slot_in_use.fill(false);
        self.h265_dpb_to_slot.fill(-1);
        self.h264_dpb_to_slot.fill(-1);
        Ok(())
    }

    /// A decoder on the decode queue whose session and DPB are created at
    /// `width` × `height` for the active sample format, its DPB shared with
    /// every queue family that reads it.
    pub(super) fn start_a_vk_decoder(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<VkVideoDecoder, VideoError> {
        let dpb_size = 16u32;
        self.dpb_slot_in_use = vec![false; dpb_size as usize];
        self.dpb_slot_frame_num = vec![0u16; dpb_size as usize];
        self.dpb_slot_poc = vec![[0i32; 2]; dpb_size as usize];

        let codec_flag = if self.config.codec == crate::encode::Codec::H265 {
            vk::VideoCodecOperationFlagsKHR::DECODE_H265
        } else {
            vk::VideoCodecOperationFlagsKHR::DECODE_H264
        };

        let mut vk_dec = VkVideoDecoder::new(
            self.ctx.clone(),
            self.decode_queue_family,
            self.decode_queue,
            codec_flag,
            self.decoded_picture_sample_format,
        )?;

        let mut families = vec![self.decode_queue_family];
        if self.transfer_queue_family != self.decode_queue_family {
            families.push(self.transfer_queue_family);
        }
        if self.config.decoded_picture_delivery == DecodedPictureDelivery::ReadBackRgba
            && self.compute_queue_family != self.decode_queue_family
            && !families.contains(&self.compute_queue_family)
        {
            families.push(self.compute_queue_family);
        }
        if families.len() > 1 {
            vk_dec.set_sharing_queue_families(families);
        }

        let sample_format = self.decoded_picture_sample_format;
        let video_fmt = VkParserDetectedVideoFormat {
            codec: codec_flag,
            coded_width: width,
            coded_height: height,
            max_num_dpb_slots: dpb_size,
            chroma_subsampling: vk::VideoChromaSubsamplingFlagsKHR::_420,
            luma_bit_depth: sample_format.vk_component_bit_depth(),
            chroma_bit_depth: sample_format.vk_component_bit_depth(),
            bit_depth_luma_minus8: sample_format.bit_depth() - 8,
            ..Default::default()
        };

        if vk_dec.start_video_sequence(&video_fmt) < 0 {
            return Err(VideoError::BitstreamError(format!(
                "VkVideoDecoder::start_video_sequence failed for a {width}x{height} {}-bit \
                 session",
                self.decoded_picture_sample_format.bit_depth()
            )));
        }
        Ok(vk_dec)
    }
}
