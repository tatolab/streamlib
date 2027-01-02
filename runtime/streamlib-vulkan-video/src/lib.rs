// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Vulkan Video encode and decode on a device that names its queues and
//! allocator through [`VulkanVideoCodecDevice`]: the
//! [`streamlib_consumer_rhi::OwnedVulkanVideoCodecDevice`] a codec module
//! owns in its helper process. Linux and Windows; elsewhere the crate is empty.
//!
//! Ported from NVIDIA nvpro-samples
//! (<https://github.com/nvpro-samples/vk_video_samples>).
#![cfg(any(target_os = "linux", target_os = "windows"))]
#![expect(
    clippy::needless_range_loop,
    clippy::field_reassign_with_default,
    clippy::too_many_arguments,
    reason = "the parsers follow the codec specs and the nvpro-samples sources: \
              syntax elements are read in order into a defaulted struct, \
              several tables are indexed by one syntax-element index, and \
              the ported functions keep their C++ parameter lists"
)]

mod annex_b_nal_units;
pub mod codec_utils;
pub mod decode;
pub mod encode;
pub mod frame_buffer;
#[cfg(test)]
mod hardware_test_codec_device;
pub mod nv12_to_rgb;
pub mod nv_video_parser;
pub mod rgb_to_nv12;
mod rgb_to_nv12_conversion_slot;
#[cfg(test)]
mod rgb_to_nv12_producers_write_tests;
mod rgba_image_on_the_codec_device;
mod rgba_pixel_buffer_video_encoder;
mod stalled_teardown_reaper;
#[cfg(test)]
mod stalled_teardown_reaper_tests;
mod times_on_a_video_queue;
mod video_error;
pub mod vk_video_decoder;
pub mod vk_video_encoder;
pub mod vk_video_parser;
mod vulkan_query_pool;
mod vulkan_video_bitstream_buffer;
mod vulkan_video_codec_device;
mod vulkan_video_decode_context;
mod vulkan_video_dpb_image;
mod vulkan_video_encode_context;
mod vulkan_video_session;

pub use annex_b_nal_units::{
    split_annex_b_nal_units, why_no_decoder_could_enter_on_these_parameter_sets,
};
pub use decode::exported_decoded_picture_memory_ring::{
    ExportedDecodedPictureMemory, OwnedDecodedPictureMemoryHandle,
};
pub use decode::{
    DecodedFrame, DecodedPictureDelivery, DecodedPictureSampleFormat, SimpleDecodedFrame,
    SimpleDecoder, SimpleDecoderConfig,
};
pub use encode::{
    Codec, ENCODES_IN_FLIGHT, EncodeFinished, EncodePacket, EncodeSubmission, EncoderUse,
    FrameNotHandedToTheEncoder, FrameType, KeptUntilTheGpuIsDoneWithIt, LONGEST_A_TEARDOWN_WAITS,
    LONGEST_AN_ENCODE_IS_WAITED_FOR, Preset, SimpleEncoder, SimpleEncoderConfig,
    SourceStillReadByTheGpu,
};
pub use nv12_to_rgb::Nv12ToRgbConverter;
pub use rgb_to_nv12::{
    RgbToNv12Converter, RgbaTextureProducedInAnotherProcess, TEXTURE_FORMATS_THE_ENCODER_READS,
};
pub(crate) use rgba_image_on_the_codec_device::RgbaImageOnTheCodecDevice;
pub use rgba_pixel_buffer_video_encoder::{
    RgbaPixelBufferProducedInAnotherProcess, RgbaPixelBufferVideoEncoder,
};
pub use stalled_teardown_reaper::{
    TeardownTheGpuOutlasted, hand_a_teardown_the_gpu_outlasted_to_the_reaper,
};
pub(crate) use times_on_a_video_queue::TimesOnAVideoQueue;
pub use video_error::{VideoError, VideoResult};
pub use vulkan_query_pool::{QueryPoolDescriptor, VideoEncodeFeedbackResult, VulkanQueryPool};
pub use vulkan_video_bitstream_buffer::{
    VideoBitstreamBufferDescriptor, VideoBitstreamDirection, VulkanVideoBitstreamBuffer,
};
pub use vulkan_video_codec_device::{VulkanVideoCodecDevice, VulkanVideoCodecQueue};
pub use vulkan_video_decode_context::VulkanVideoDecodeContext;
pub use vulkan_video_dpb_image::{VideoDpbDirection, VideoDpbImageDescriptor, VulkanVideoDpbImage};
pub use vulkan_video_encode_context::{
    VulkanVideoEncodeContext, create_nv12_ycbcr_conversion_for_video_image_views,
};
pub use vulkan_video_session::{
    VIDEO_DECODE_CODEC_OPERATIONS, VIDEO_ENCODE_CODEC_OPERATIONS, VideoCodecOperationDirection,
    VideoSessionDescriptor, VideoSessionParametersAddInfo, VideoSessionParametersDescriptor,
    VulkanVideoSession, VulkanVideoSessionParameters,
};
