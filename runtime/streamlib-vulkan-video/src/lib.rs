// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Vulkan Video encode and decode on a device that names its queues and
//! allocator through [`VulkanVideoCodecDevice`]: the
//! [`streamlib_consumer_rhi::OwnedVulkanVideoCodecDevice`] a codec module
//! owns in its helper process. Linux only; elsewhere the crate is empty.
//!
//! Ported from NVIDIA nvpro-samples
//! (<https://github.com/nvpro-samples/vk_video_samples>).
#![cfg_attr(
    target_os = "linux",
    expect(
        clippy::needless_range_loop,
        clippy::field_reassign_with_default,
        clippy::too_many_arguments,
        reason = "the parsers follow the codec specs and the nvpro-samples sources: \
                  syntax elements are read in order into a defaulted struct, \
                  several tables are indexed by one syntax-element index, and \
                  the ported functions keep their C++ parameter lists"
    )
)]

#[cfg(target_os = "linux")]
mod annex_b_nal_units;
#[cfg(target_os = "linux")]
pub mod codec_utils;
#[cfg(target_os = "linux")]
pub mod decode;
#[cfg(target_os = "linux")]
pub mod encode;
#[cfg(target_os = "linux")]
pub mod frame_buffer;
#[cfg(all(test, target_os = "linux"))]
mod hardware_test_codec_device;
#[cfg(target_os = "linux")]
pub mod nv12_to_rgb;
#[cfg(target_os = "linux")]
pub mod nv_video_parser;
#[cfg(target_os = "linux")]
pub mod rgb_to_nv12;
#[cfg(target_os = "linux")]
mod rgb_to_nv12_conversion_slot;
#[cfg(all(test, target_os = "linux"))]
mod rgb_to_nv12_producers_write_tests;
#[cfg(target_os = "linux")]
mod rgba_image_on_the_codec_device;
#[cfg(target_os = "linux")]
mod rgba_pixel_buffer_video_encoder;
#[cfg(target_os = "linux")]
mod stalled_teardown_reaper;
#[cfg(all(test, target_os = "linux"))]
mod stalled_teardown_reaper_tests;
#[cfg(target_os = "linux")]
mod video_error;
#[cfg(target_os = "linux")]
pub mod vk_video_decoder;
#[cfg(target_os = "linux")]
pub mod vk_video_encoder;
#[cfg(target_os = "linux")]
pub mod vk_video_parser;
#[cfg(target_os = "linux")]
mod vulkan_query_pool;
#[cfg(target_os = "linux")]
mod vulkan_video_bitstream_buffer;
#[cfg(target_os = "linux")]
mod vulkan_video_codec_device;
#[cfg(target_os = "linux")]
mod vulkan_video_decode_context;
#[cfg(target_os = "linux")]
mod vulkan_video_dpb_image;
#[cfg(target_os = "linux")]
mod vulkan_video_encode_context;
#[cfg(target_os = "linux")]
mod vulkan_video_session;

#[cfg(target_os = "linux")]
pub use annex_b_nal_units::{
    split_annex_b_nal_units, why_no_decoder_could_enter_on_these_parameter_sets,
};
#[cfg(target_os = "linux")]
pub use decode::exported_decoded_picture_dma_buf_ring::ExportedDecodedPictureDmaBuf;
#[cfg(target_os = "linux")]
pub use decode::{
    DecodedFrame, DecodedPictureDelivery, DecodedPictureSampleFormat, SimpleDecodedFrame,
    SimpleDecoder, SimpleDecoderConfig,
};
#[cfg(target_os = "linux")]
pub use encode::{
    Codec, ENCODES_IN_FLIGHT, EncodeFinished, EncodePacket, EncodeSubmission,
    FrameNotHandedToTheEncoder, FrameType, KeptUntilTheGpuIsDoneWithIt, LONGEST_A_TEARDOWN_WAITS,
    LONGEST_AN_ENCODE_IS_WAITED_FOR, Preset, SimpleEncoder, SimpleEncoderConfig,
    SourceStillReadByTheGpu,
};
#[cfg(target_os = "linux")]
pub use nv12_to_rgb::Nv12ToRgbConverter;
#[cfg(target_os = "linux")]
pub use rgb_to_nv12::{
    RgbToNv12Converter, RgbaTextureProducedInAnotherProcess, TEXTURE_FORMATS_THE_ENCODER_READS,
};
#[cfg(target_os = "linux")]
pub(crate) use rgba_image_on_the_codec_device::RgbaImageOnTheCodecDevice;
#[cfg(target_os = "linux")]
pub use rgba_pixel_buffer_video_encoder::{
    RgbaPixelBufferProducedInAnotherProcess, RgbaPixelBufferVideoEncoder,
};
#[cfg(target_os = "linux")]
pub use stalled_teardown_reaper::{
    TeardownTheGpuOutlasted, hand_a_teardown_the_gpu_outlasted_to_the_reaper,
};
#[cfg(target_os = "linux")]
pub use video_error::{VideoError, VideoResult};
#[cfg(target_os = "linux")]
pub use vulkan_query_pool::{QueryPoolDescriptor, VideoEncodeFeedbackResult, VulkanQueryPool};
#[cfg(target_os = "linux")]
pub use vulkan_video_bitstream_buffer::{
    VideoBitstreamBufferDescriptor, VideoBitstreamDirection, VulkanVideoBitstreamBuffer,
};
#[cfg(target_os = "linux")]
pub use vulkan_video_codec_device::{VulkanVideoCodecDevice, VulkanVideoCodecQueue};
#[cfg(target_os = "linux")]
pub use vulkan_video_decode_context::VulkanVideoDecodeContext;
#[cfg(target_os = "linux")]
pub use vulkan_video_dpb_image::{VideoDpbDirection, VideoDpbImageDescriptor, VulkanVideoDpbImage};
#[cfg(target_os = "linux")]
pub use vulkan_video_encode_context::{
    VulkanVideoEncodeContext, create_nv12_ycbcr_conversion_for_video_image_views,
};
#[cfg(target_os = "linux")]
pub use vulkan_video_session::{
    VIDEO_DECODE_CODEC_OPERATIONS, VIDEO_ENCODE_CODEC_OPERATIONS, VideoCodecOperationDirection,
    VideoSessionDescriptor, VideoSessionParametersAddInfo, VideoSessionParametersDescriptor,
    VulkanVideoSession, VulkanVideoSessionParameters,
};
