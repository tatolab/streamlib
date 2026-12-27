// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The codec layer's error.

use vulkanalia::vk;

/// Errors that can occur during video context or session creation.
#[derive(Debug)]
pub enum VideoError {
    /// A Vulkan API call returned an error.
    Vulkan(vk::Result),
    /// The requested codec is not supported by the device.
    CodecNotSupported(vk::VideoCodecOperationFlagsKHR),
    /// No suitable queue family found.
    NoVideoQueueFamily,
    /// No suitable memory type found.
    NoSuitableMemoryType,
    /// The parser encountered an invalid bitstream.
    BitstreamError(String),
    /// A required video format is not supported.
    FormatNotSupported(vk::Format),
    /// A resource descriptor the codec was handed cannot describe a resource.
    Configuration(String),
    /// A device-level operation failed: an allocation, a submit, a session.
    Rhi(String),
    /// A stream signals an H.273 `matrix_coefficients` no Vulkan sampler
    /// YCbCr model converts.
    MatrixCoefficientsNotConvertible(u8),
    /// The driver holds as many video sessions as it allows, counted across
    /// every process on the machine, so the named session was not created;
    /// one can be once another session ends.
    VideoSessionLimitReached { session_label: String },
    /// A stream's SPS states samples this decoder does not decode — a chroma
    /// format or bit depth, or one the picture delivery asked for does not
    /// carry; `decoded_here` names what it does decode.
    ProjectSampleFormatNotDecoded {
        codec: &'static str,
        chroma_format_idc: u32,
        bit_depth_luma: u32,
        bit_depth_chroma: u32,
        decoded_here: &'static str,
    },
    /// The device's Vulkan Video decode does not support the profile a
    /// stream needs, as `vkGetPhysicalDeviceVideoCapabilitiesKHR` answered.
    DecodeProfileNotSupportedByTheDevice {
        profile: &'static str,
        answer: vk::Result,
    },
    /// No session opened for pictures coded wider or taller than the device
    /// states it takes in `codec_operation`; `refusal` is what stopped it.
    CodedPictureLargerThanTheDeviceTakes {
        codec_operation: vk::VideoCodecOperationFlagsKHR,
        coded_extent: vk::Extent2D,
        largest_coded_extent: vk::Extent2D,
        refusal: Box<VideoError>,
    },
    /// No session opened for a decoder's configured `max_width` and
    /// `max_height`, which are more than the device states it takes in
    /// `codec_operation`; `refusal` is what stopped it.
    ConfiguredDecodeExtentLargerThanTheDeviceTakes {
        codec_operation: vk::VideoCodecOperationFlagsKHR,
        configured_extent: vk::Extent2D,
        largest_coded_extent: vk::Extent2D,
        refusal: Box<VideoError>,
    },
    /// The frame the encoder was handed as `submission_number` did not
    /// finish encoding within `waited`, so it was let go of unread instead
    /// of waited on further.
    EncodeStalled {
        submission_number: u64,
        waited: std::time::Duration,
    },
    /// The frame handed as `submission_number` predicts from frame
    /// `frame_not_encoded`, which was not encoded, so it is let go of too.
    EncodedFromAFrameNotEncoded {
        submission_number: u64,
        frame_not_encoded: u64,
    },
    /// Every encode slot is held, the next one by frame `frame_holding_it`,
    /// which the GPU still holds after it was let go of unread, so no frame
    /// is taken until the GPU is done with it.
    EncodeSlotStillOnTheGpu { frame_holding_it: u64 },
    /// A pixel buffer's copy into the encoder's canvas did not land within
    /// `waited`; the canvas is not written again until it has.
    PixelBufferCopyStalled { waited: std::time::Duration },
    /// The last pixel buffer's copy into the encoder's canvas is still on
    /// the GPU, so the next is not copied over it.
    PixelBufferCopyStillOnTheGpu,
}

impl std::fmt::Display for VideoError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::Vulkan(r) => write!(f, "Vulkan error: {:?}", r),
            Self::CodecNotSupported(op) => write!(f, "Codec not supported: {:?}", op),
            Self::NoVideoQueueFamily => write!(f, "No video queue family found"),
            Self::NoSuitableMemoryType => write!(f, "No suitable memory type found"),
            Self::BitstreamError(msg) => write!(f, "Bitstream error: {}", msg),
            Self::FormatNotSupported(fmt) => write!(f, "Format not supported: {:?}", fmt),
            Self::Configuration(msg) => write!(f, "{}", msg),
            Self::Rhi(msg) => write!(f, "{}", msg),
            Self::MatrixCoefficientsNotConvertible(matrix_coefficients) => write!(
                f,
                "the stream signals matrix_coefficients {matrix_coefficients}, which no Vulkan \
                 sampler YCbCr model converts"
            ),
            Self::VideoSessionLimitReached { session_label } => write!(
                f,
                "video session '{session_label}' was not created: the GPU's driver already holds \
                 as many video sessions as it allows on this machine"
            ),
            Self::ProjectSampleFormatNotDecoded {
                codec,
                chroma_format_idc,
                bit_depth_luma,
                bit_depth_chroma,
                decoded_here,
            } => write!(
                f,
                "the {codec} stream's SPS states chroma_format_idc {chroma_format_idc} with \
                 {bit_depth_luma}-bit luma and {bit_depth_chroma}-bit chroma, which is not \
                 decoded: {decoded_here}"
            ),
            Self::DecodeProfileNotSupportedByTheDevice { profile, answer } => write!(
                f,
                "the device's Vulkan Video decode does not support {profile} (the capability \
                 query answered {answer:?})"
            ),
            Self::CodedPictureLargerThanTheDeviceTakes {
                codec_operation,
                coded_extent,
                largest_coded_extent,
                refusal,
            } => write!(
                f,
                "a picture coded at {}x{} is larger than this GPU states it takes, {} up to \
                 {}x{}, and no session opened for it: {refusal}",
                coded_extent.width,
                coded_extent.height,
                codec_operation_as_a_person_reads_it(*codec_operation),
                largest_coded_extent.width,
                largest_coded_extent.height
            ),
            Self::ConfiguredDecodeExtentLargerThanTheDeviceTakes {
                codec_operation,
                configured_extent,
                largest_coded_extent,
                refusal,
            } => write!(
                f,
                "the decoder's max_width {} and max_height {} are more than this GPU states it \
                 takes, {} up to {}x{}, and no session opened for them: {refusal}",
                configured_extent.width,
                configured_extent.height,
                codec_operation_as_a_person_reads_it(*codec_operation),
                largest_coded_extent.width,
                largest_coded_extent.height
            ),
            Self::EncodeStalled {
                submission_number,
                waited,
            } => write!(
                f,
                "frame {submission_number} did not finish encoding within {waited:?}, so it was \
                 let go of unread; the next frame starts a new group"
            ),
            Self::EncodedFromAFrameNotEncoded {
                submission_number,
                frame_not_encoded,
            } => write!(
                f,
                "frame {submission_number} predicts from frame {frame_not_encoded}, which was not \
                 encoded, so it was let go of too; the next frame starts a new group"
            ),
            Self::PixelBufferCopyStalled { waited } => write!(
                f,
                "a pixel buffer's copy into the encoder's canvas did not land within {waited:?}; \
                 the canvas is not written again until it has"
            ),
            Self::PixelBufferCopyStillOnTheGpu => write!(
                f,
                "the last pixel buffer's copy into the encoder's canvas is still on the GPU, so \
                 the next is not copied over it"
            ),
            Self::EncodeSlotStillOnTheGpu { frame_holding_it } => write!(
                f,
                "every encode slot is held, the next by frame {frame_holding_it}, which the GPU \
                 still holds after it was let go of unread; no frame is taken until the GPU is \
                 done with it"
            ),
        }
    }
}

impl std::error::Error for VideoError {}

fn codec_operation_as_a_person_reads_it(
    codec_operation: vk::VideoCodecOperationFlagsKHR,
) -> String {
    match codec_operation {
        vk::VideoCodecOperationFlagsKHR::DECODE_H264 => "H.264 decode".to_owned(),
        vk::VideoCodecOperationFlagsKHR::DECODE_H265 => "H.265 decode".to_owned(),
        vk::VideoCodecOperationFlagsKHR::ENCODE_H264 => "H.264 encode".to_owned(),
        vk::VideoCodecOperationFlagsKHR::ENCODE_H265 => "H.265 encode".to_owned(),
        codec_operation => format!("{codec_operation:?}"),
    }
}

impl From<vk::Result> for VideoError {
    fn from(r: vk::Result) -> Self {
        Self::Vulkan(r)
    }
}

impl From<vk::ErrorCode> for VideoError {
    fn from(e: vk::ErrorCode) -> Self {
        Self::Vulkan(vk::Result::from(e))
    }
}

impl From<streamlib_consumer_rhi::ConsumerRhiError> for VideoError {
    fn from(e: streamlib_consumer_rhi::ConsumerRhiError) -> Self {
        Self::Rhi(e.to_string())
    }
}

/// The codec layer's result.
pub type VideoResult<T> = Result<T, VideoError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_video_error_display() {
        let e = VideoError::Vulkan(vk::Result::ERROR_DEVICE_LOST);
        assert!(format!("{}", e).contains("DEVICE_LOST"));

        let e = VideoError::NoVideoQueueFamily;
        assert!(format!("{}", e).contains("queue family"));
    }
}
