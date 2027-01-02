// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! GPU RGB(A) → NV12 color-space converter using a Vulkan compute shader.
//!
//! Based on pyroenc's `rgb_to_yuv.comp` shader (MIT, Arntzen Software AS).
//! Uses BT.709 color matrix with TV range (16-235 luma, 16-240 chroma),
//! 6-tap left-sited chroma filter.
//!
//! Each slot owns two NV12 images: a STORAGE compute-output image (no video
//! profile chained) and a VIDEO_ENCODE_SRC_KHR image (profile chained). A
//! per-plane vkCmdCopyImage moves data from the first to the second every
//! frame. The split is required because no NVIDIA encode profile reports
//! `STORAGE` as a supported usage via vkGetPhysicalDeviceVideoFormatPropertiesKHR
//! (VUID-VkImageCreateInfo-pNext-06811).
//!
//! The converter owns its compute pipeline and a ring of conversion slots,
//! each with the per-plane reinterpreted-format storage views the shader
//! writes through and its own command buffer for recording the surrounding
//! barriers + copy; a timeline, not a fence, says each conversion is done.

use std::sync::Arc;

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;
use vulkanalia_vma as vma;

use streamlib_consumer_rhi::{
    ConsumerVulkanTexture, ConsumerVulkanTimelineSemaphore, SampledImageReadLayout, TextureFormat,
    VulkanLayout,
};

use crate::encode::{
    KeptUntilTheGpuIsDoneWithIt, LONGEST_A_TEARDOWN_WAITS, TimelineValueOnTheGpu,
    create_timeline_at_zero,
};
use crate::rgb_to_nv12_conversion_slot::{Nv12ConversionSlot, Nv12ConversionSlotShape};
use crate::{VideoError, VulkanVideoCodecDevice, VulkanVideoEncodeContext};

/// An RGBA source published in a layout it is not sampled in, which the
/// converter barriers out of before its dispatch reads it.
#[derive(Clone, Copy, Debug)]
pub struct RgbaSourceImageBarrierIntoItsSampledLayout {
    /// The source image the sampled view is a view of.
    pub rgba_image: vk::Image,
    /// The layout the source was published in.
    pub published_layout: vk::ImageLayout,
}

pub(crate) const SINGLE_MIP_SINGLE_LAYER_COLOR_SUBRESOURCE_RANGE: vk::ImageSubresourceRange =
    vk::ImageSubresourceRange {
        aspect_mask: vk::ImageAspectFlags::COLOR,
        base_mip_level: 0,
        level_count: 1,
        base_array_layer: 0,
        layer_count: 1,
    };

/// Pre-compiled SPIR-V bytecode for the RGB→NV12 compute shader.
const SHADER_SPIRV: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/rgb_to_nv12.spv"));

/// Binding shape of `rgb_to_nv12.comp`:
/// - 0: SAMPLED_IMAGE — input RGBA texture (texture2D, texelFetch).
/// - 1: STORAGE_IMAGE — luma output plane (R8, reinterpreted view of NV12 plane 0).
/// - 2: STORAGE_IMAGE — chroma output plane (RG8, reinterpreted view of NV12 plane 1).
const BINDINGS: [(u32, vk::DescriptorType); 3] = [
    (0, vk::DescriptorType::SAMPLED_IMAGE),
    (1, vk::DescriptorType::STORAGE_IMAGE),
    (2, vk::DescriptorType::STORAGE_IMAGE),
];

/// Push constants passed to the compute shader.
#[repr(C)]
#[derive(Clone, Copy)]
struct PushConstants {
    resolution: [i32; 2],
}

/// The `rgb_to_nv12.comp` pipeline and one descriptor set per conversion
/// slot, each rewritten before its slot's dispatch: a slot is converted into
/// again only once the encode that read it completed, so its set is never in
/// flight twice.
struct RgbToNv12ComputePipeline {
    descriptor_set_layout: vk::DescriptorSetLayout,
    pipeline_layout: vk::PipelineLayout,
    pipeline: vk::Pipeline,
    descriptor_pool: vk::DescriptorPool,
    descriptor_sets: Vec<vk::DescriptorSet>,
}

impl RgbToNv12ComputePipeline {
    unsafe fn new(device: &vulkanalia::Device, set_count: u32) -> Result<Self, VideoError> {
        unsafe {
            let layout_bindings = BINDINGS.map(|(binding, descriptor_type)| {
                vk::DescriptorSetLayoutBinding::builder()
                    .binding(binding)
                    .descriptor_type(descriptor_type)
                    .descriptor_count(1)
                    .stage_flags(vk::ShaderStageFlags::COMPUTE)
                    .build()
            });
            let descriptor_set_layout = device.create_descriptor_set_layout(
                &vk::DescriptorSetLayoutCreateInfo::builder().bindings(&layout_bindings),
                None,
            )?;
            let push_constant_ranges = [vk::PushConstantRange::builder()
                .stage_flags(vk::ShaderStageFlags::COMPUTE)
                .offset(0)
                .size(std::mem::size_of::<PushConstants>() as u32)
                .build()];
            let set_layouts = [descriptor_set_layout];
            let pipeline_layout = device.create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo::builder()
                    .set_layouts(&set_layouts)
                    .push_constant_ranges(&push_constant_ranges),
                None,
            )?;
            let (spirv_word_bytes, _) = SHADER_SPIRV.as_chunks::<4>();
            let spirv_words: Vec<u32> = spirv_word_bytes
                .iter()
                .map(|word| u32::from_le_bytes(*word))
                .collect();
            let shader_module = device.create_shader_module(
                &vk::ShaderModuleCreateInfo::builder()
                    .code_size(SHADER_SPIRV.len())
                    .code(&spirv_words),
                None,
            )?;
            let stage = vk::PipelineShaderStageCreateInfo::builder()
                .stage(vk::ShaderStageFlags::COMPUTE)
                .module(shader_module)
                .name(b"main\0");
            let pipeline_info = vk::ComputePipelineCreateInfo::builder()
                .stage(stage)
                .layout(pipeline_layout);
            let pipeline_result =
                device.create_compute_pipelines(vk::PipelineCache::null(), &[pipeline_info], None);
            device.destroy_shader_module(shader_module, None);
            let pipeline = pipeline_result?.0[0];
            let pool_sizes = [
                vk::DescriptorPoolSize::builder()
                    .type_(vk::DescriptorType::SAMPLED_IMAGE)
                    .descriptor_count(set_count)
                    .build(),
                vk::DescriptorPoolSize::builder()
                    .type_(vk::DescriptorType::STORAGE_IMAGE)
                    .descriptor_count(2 * set_count)
                    .build(),
            ];
            let descriptor_pool = device.create_descriptor_pool(
                &vk::DescriptorPoolCreateInfo::builder()
                    .max_sets(set_count)
                    .pool_sizes(&pool_sizes),
                None,
            )?;
            let every_set_layout = vec![descriptor_set_layout; set_count as usize];
            let descriptor_sets = device.allocate_descriptor_sets(
                &vk::DescriptorSetAllocateInfo::builder()
                    .descriptor_pool(descriptor_pool)
                    .set_layouts(&every_set_layout),
            )?;
            Ok(Self {
                descriptor_set_layout,
                pipeline_layout,
                pipeline,
                descriptor_pool,
                descriptor_sets,
            })
        }
    }

    /// Point the set at this dispatch's images, then record the bind, push
    /// constants and dispatch into `command_buffer`.
    #[allow(
        clippy::too_many_arguments,
        reason = "each argument is a separate piece of the dispatch the caller already holds"
    )]
    unsafe fn record(
        &self,
        device: &vulkanalia::Device,
        command_buffer: vk::CommandBuffer,
        descriptor_set: vk::DescriptorSet,
        rgba_image_view: vk::ImageView,
        rgba_image_layout: SampledImageReadLayout,
        luma_view: vk::ImageView,
        chroma_view: vk::ImageView,
        push_constants: PushConstants,
        group_count_x: u32,
        group_count_y: u32,
    ) {
        unsafe {
            let rgba_image_info = [vk::DescriptorImageInfo::builder()
                .image_view(rgba_image_view)
                .image_layout(rgba_image_layout.as_vk())
                .build()];
            let luma_image_info = [vk::DescriptorImageInfo::builder()
                .image_view(luma_view)
                .image_layout(vk::ImageLayout::GENERAL)
                .build()];
            let chroma_image_info = [vk::DescriptorImageInfo::builder()
                .image_view(chroma_view)
                .image_layout(vk::ImageLayout::GENERAL)
                .build()];
            let writes = [
                vk::WriteDescriptorSet::builder()
                    .dst_set(descriptor_set)
                    .dst_binding(0)
                    .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                    .image_info(&rgba_image_info)
                    .build(),
                vk::WriteDescriptorSet::builder()
                    .dst_set(descriptor_set)
                    .dst_binding(1)
                    .descriptor_type(vk::DescriptorType::STORAGE_IMAGE)
                    .image_info(&luma_image_info)
                    .build(),
                vk::WriteDescriptorSet::builder()
                    .dst_set(descriptor_set)
                    .dst_binding(2)
                    .descriptor_type(vk::DescriptorType::STORAGE_IMAGE)
                    .image_info(&chroma_image_info)
                    .build(),
            ];
            device.update_descriptor_sets(&writes, &[] as &[vk::CopyDescriptorSet]);
            device.cmd_bind_pipeline(
                command_buffer,
                vk::PipelineBindPoint::COMPUTE,
                self.pipeline,
            );
            device.cmd_bind_descriptor_sets(
                command_buffer,
                vk::PipelineBindPoint::COMPUTE,
                self.pipeline_layout,
                0,
                &[descriptor_set],
                &[],
            );
            let push_constant_bytes = std::slice::from_raw_parts(
                (&push_constants as *const PushConstants).cast::<u8>(),
                std::mem::size_of::<PushConstants>(),
            );
            device.cmd_push_constants(
                command_buffer,
                self.pipeline_layout,
                vk::ShaderStageFlags::COMPUTE,
                0,
                push_constant_bytes,
            );
            device.cmd_dispatch(command_buffer, group_count_x, group_count_y, 1);
        }
    }

    unsafe fn destroy(&self, device: &vulkanalia::Device) {
        unsafe {
            device.destroy_descriptor_pool(self.descriptor_pool, None);
            device.destroy_pipeline(self.pipeline, None);
            device.destroy_pipeline_layout(self.pipeline_layout, None);
            device.destroy_descriptor_set_layout(self.descriptor_set_layout, None);
        }
    }
}

/// The formats of a texture the encoder reads a picture in.
pub const TEXTURE_FORMATS_THE_ENCODER_READS: [TextureFormat; 4] = [
    TextureFormat::Rgba8Unorm,
    TextureFormat::Rgba8UnormSrgb,
    TextureFormat::Bgra8Unorm,
    TextureFormat::Bgra8UnormSrgb,
];

/// The layouts a producer leaves a color texture in.
pub(crate) const LAYOUTS_A_TEXTURE_THE_ENCODER_READS_IS_PUBLISHED_IN: [VulkanLayout; 5] = [
    VulkanLayout::GENERAL,
    VulkanLayout::COLOR_ATTACHMENT_OPTIMAL,
    VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
    VulkanLayout::TRANSFER_SRC_OPTIMAL,
    VulkanLayout::TRANSFER_DST_OPTIMAL,
];

/// A texture another process wrote, which a conversion reads: the
/// conversion's submission waits on the GPU for the write its frame names,
/// then acquires the texture from the producer's queue family in the layout
/// it was published in, and releases it back once the dispatch has read it.
///
/// The encoder keeps all of it until the GPU is done with the frame.
pub struct RgbaTextureProducedInAnotherProcess {
    pub texture: Arc<ConsumerVulkanTexture>,
    pub published_layout: VulkanLayout,
    /// The producer's `produce_done` timeline and the value its write
    /// signals; a value of 0 names a write done before the frame was sent.
    ///
    /// The work that signals a value above 0 must already be submitted. The
    /// conversion waits for it on the compute queue every session on the
    /// device shares, so until the value is reached no session's conversion
    /// or pixel buffer copy behind it runs, and each held past the bound it is
    /// waited for is reported stalled.
    pub produce_done: Option<Arc<ConsumerVulkanTimelineSemaphore>>,
    pub produce_done_value: u64,
    /// What holds the texture's surface checked out, so its producer leaves
    /// it unwritten; with `None`, the caller itself keeps the producer from
    /// writing it until the GPU lets the frame go.
    pub check_out: Option<KeptUntilTheGpuIsDoneWithIt>,
}

/// The RGBA picture one conversion reads: when another queue or process
/// writes it, the timeline value that write signals, which the conversion
/// waits for on the GPU, and when it is another process's texture, the
/// ownership the conversion acquires and releases around its read.
pub(crate) struct RgbaSourceOfAConversion<'source> {
    pub(crate) rgba_image_view: vk::ImageView,
    pub(crate) rgba_image_layout: SampledImageReadLayout,
    pub(crate) rgba_source_barrier: Option<RgbaSourceImageBarrierIntoItsSampledLayout>,
    pub(crate) source_width: u32,
    pub(crate) source_height: u32,
    pub(crate) producers_write: Option<TimelineValueOnTheGpu>,
    pub(crate) owned_by_another_process: Option<RgbaTextureOwnedByAnotherProcess<'source>>,
}

/// A texture another process owns, published in `published_layout`.
pub(crate) struct RgbaTextureOwnedByAnotherProcess<'source> {
    pub(crate) texture: &'source ConsumerVulkanTexture,
    pub(crate) published_layout: VulkanLayout,
}

impl RgbaTextureProducedInAnotherProcess {
    /// The GPU wait for the write the frame names — none for a write done
    /// before the frame was sent — and the ownership the conversion takes
    /// around its read; refused for a frame that names a value its texture
    /// has no timeline to reach.
    pub(crate) fn the_write_to_wait_for_and_the_ownership(
        &self,
    ) -> Result<
        (
            Option<TimelineValueOnTheGpu>,
            RgbaTextureOwnedByAnotherProcess<'_>,
        ),
        VideoError,
    > {
        let producers_write = the_producers_write_to_wait_for(
            self.produce_done_value,
            self.produce_done
                .as_deref()
                .map(ConsumerVulkanTimelineSemaphore::semaphore),
        )?;
        Ok((
            producers_write,
            RgbaTextureOwnedByAnotherProcess {
                texture: &self.texture,
                published_layout: self.published_layout,
            },
        ))
    }
}

/// The write a frame naming `produce_done_value` on the timeline
/// `produce_done` waits for: none for a value of 0, a write done before the
/// frame was sent; refused for a value with no timeline to reach it.
pub(crate) fn the_producers_write_to_wait_for(
    produce_done_value: u64,
    produce_done: Option<vk::Semaphore>,
) -> Result<Option<TimelineValueOnTheGpu>, VideoError> {
    match (produce_done_value, produce_done) {
        (0, _) => Ok(None),
        (value, Some(timeline)) => Ok(Some(TimelineValueOnTheGpu { timeline, value })),
        (value, None) => Err(VideoError::Configuration(format!(
            "the frame names produce_done value {value}, but its texture was imported with no \
             produce_done timeline to wait on"
        ))),
    }
}

/// How many descriptor sets `slot_count` conversion slots take, one each:
/// refused for none, as Vulkan takes no descriptor pool of zero sets, and for
/// more than the pool's descriptor counts hold.
pub(crate) fn the_descriptor_sets_slots_take(slot_count: usize) -> Result<u32, VideoError> {
    u32::try_from(slot_count)
        .ok()
        .filter(|&set_count| set_count > 0 && set_count.checked_mul(2).is_some())
        .ok_or_else(|| {
            VideoError::Configuration(format!(
                "an RGB→NV12 converter takes from 1 to {} conversion slots, not {slot_count}",
                u32::MAX / 2
            ))
        })
}

/// The encode-src NV12 picture a conversion leaves in
/// `VIDEO_ENCODE_SRC_KHR`, and the converter's timeline value that says it
/// is written.
pub(crate) struct Nv12ConvertedOnTheGpu {
    pub(crate) nv12_view: vk::ImageView,
    pub(crate) converted: TimelineValueOnTheGpu,
}

/// GPU RGB(A) → NV12 converter.
///
/// Owns a compute pipeline and a ring of conversion slots, each two NV12
/// images (compute-output + encode-src) joined by a per-plane
/// vkCmdCopyImage. The encode-src images use `CONCURRENT` sharing between
/// the compute and encode queue families so they can be used as
/// `VIDEO_ENCODE_SRC` without queue family ownership transfers. Nothing here
/// waits on the CPU: each conversion signals the converter's timeline, which
/// the encode that reads it waits for on the GPU.
pub struct RgbToNv12Converter {
    device: vulkanalia::Device,
    allocator: Arc<vma::Allocator>,

    compute_pipeline: RgbToNv12ComputePipeline,
    conversion_slots: Vec<Nv12ConversionSlot>,
    command_pool: vk::CommandPool,
    converted_timeline: vk::Semaphore,
    last_converted_value: u64,

    // Queue
    compute_queue: vk::Queue,
    compute_queue_family: u32,

    // The device the converter submits through.
    codec_device: Arc<dyn VulkanVideoCodecDevice>,

    // Dimensions
    width: u32,
    height: u32,
}

impl RgbToNv12Converter {
    /// Create a new RGB→NV12 converter with `slot_count` conversion slots.
    ///
    /// # Arguments
    ///
    /// * `ctx` - Shared Vulkan device context (provides device + VMA allocator)
    /// * `width` - Image width in pixels (must be even)
    /// * `height` - Image height in pixels (must be even)
    /// * `compute_queue_family` - Queue family index with COMPUTE support
    /// * `compute_queue` - Queue from the compute family
    /// * `encode_queue_family` - Queue family index for video encode (for CONCURRENT sharing)
    /// * `codec_flag` - Codec operation flag for the video profile
    /// * `slot_count` - How many conversions may be on the GPU at once, at
    ///   least one
    ///
    /// # Safety
    ///
    /// `compute_queue` must be a queue of `compute_queue_family` on `ctx`'s device,
    /// and `encode_queue_family` must be a queue family of that device.
    pub unsafe fn new(
        ctx: &Arc<VulkanVideoEncodeContext>,
        width: u32,
        height: u32,
        compute_queue_family: u32,
        compute_queue: vk::Queue,
        encode_queue_family: u32,
        codec_flag: vk::VideoCodecOperationFlagsKHR,
        tuning_mode: vk::VideoEncodeTuningModeKHR,
        slot_count: usize,
    ) -> Result<Self, VideoError> {
        unsafe {
            let device = ctx.device().clone();
            let allocator = ctx.allocator().clone();
            let codec_device = Arc::clone(ctx.codec_device());
            let set_count = the_descriptor_sets_slots_take(slot_count)?;
            let compute_pipeline = RgbToNv12ComputePipeline::new(&device, set_count)?;
            // The converter owns each resource from here on, so a refusal
            // below drops it and destroys what was built; its destructor
            // passes over the handles still null.
            let mut converter = Self {
                device: device.clone(),
                allocator,
                compute_pipeline,
                conversion_slots: Vec::with_capacity(slot_count),
                command_pool: vk::CommandPool::null(),
                converted_timeline: vk::Semaphore::null(),
                last_converted_value: 0,
                compute_queue,
                compute_queue_family,
                codec_device,
                width,
                height,
            };
            converter.command_pool = device.create_command_pool(
                &vk::CommandPoolCreateInfo::builder()
                    .queue_family_index(compute_queue_family)
                    .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
                None,
            )?;
            converter.converted_timeline = create_timeline_at_zero(&device)?;

            // The profile list MUST match the video session profile exactly,
            // including the encode_usage pNext chain. Keep every field here in
            // sync with `encode/session.rs` and `encode/staging.rs`.
            let mut h264_profile = vk::VideoEncodeH264ProfileInfoKHR::builder()
                .std_profile_idc(vk::video::STD_VIDEO_H264_PROFILE_IDC_HIGH);
            let mut h265_profile = vk::VideoEncodeH265ProfileInfoKHR::builder()
                .std_profile_idc(vk::video::STD_VIDEO_H265_PROFILE_IDC_MAIN);
            let mut encode_usage = vk::VideoEncodeUsageInfoKHR::builder().tuning_mode(tuning_mode);
            let mut profile_info = vk::VideoProfileInfoKHR::builder()
                .video_codec_operation(codec_flag)
                .chroma_subsampling(vk::VideoChromaSubsamplingFlagsKHR::_420)
                .luma_bit_depth(vk::VideoComponentBitDepthFlagsKHR::_8)
                .chroma_bit_depth(vk::VideoComponentBitDepthFlagsKHR::_8)
                .push_next(&mut encode_usage);
            if codec_flag == vk::VideoCodecOperationFlagsKHR::ENCODE_H264 {
                profile_info = profile_info.push_next(&mut h264_profile);
            } else {
                profile_info = profile_info.push_next(&mut h265_profile);
            }
            let profile_list = vk::VideoProfileListInfoKHR::builder()
                .profiles(std::slice::from_ref(&profile_info))
                .build();
            let shape = Nv12ConversionSlotShape {
                width,
                height,
                queue_families: [compute_queue_family, encode_queue_family],
                encode_profile_list: &profile_list,
            };
            let command_buffers = device.allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::builder()
                    .command_pool(converter.command_pool)
                    .level(vk::CommandBufferLevel::PRIMARY)
                    .command_buffer_count(set_count),
            )?;
            let descriptor_sets = converter.compute_pipeline.descriptor_sets.clone();
            for (command_buffer, descriptor_set) in command_buffers.into_iter().zip(descriptor_sets)
            {
                let slot = Nv12ConversionSlot::new(ctx, &shape, command_buffer, descriptor_set)?;
                converter.conversion_slots.push(slot);
            }
            Ok(converter)
        }
    }

    /// Convert `source` into conversion slot `slot_index` on the GPU and
    /// return once it is submitted: the returned timeline value says the
    /// encode-src NV12 picture is written and in `VIDEO_ENCODE_SRC_KHR`.
    ///
    /// The caller hands out slot `slot_index` only once the GPU is done with
    /// the frame that held it before. The submission first waits on the GPU
    /// for the write a texture from another process names. The input is
    /// sampled in its sampled layout, barriered into it ahead of the
    /// dispatch when `rgba_source_barrier` is given.
    ///
    /// `source_width` / `source_height` are the real extent of the image
    /// behind `rgba_image_view`: the shader clamps every fetch to it, so a
    /// source smaller than the converter's codec-aligned extent yields
    /// edge-replicated padding rows/columns — the region the SPS conformance
    /// crop hides — instead of out-of-bounds fetches of undefined pixels.
    ///
    /// # Safety
    ///
    /// `rgba_image_view` must be a live view on the converter's device over an
    /// image of `source_width` × `source_height`, live until the conversion
    /// completes.
    pub(crate) unsafe fn convert_into_slot(
        &mut self,
        slot_index: usize,
        source: &RgbaSourceOfAConversion<'_>,
    ) -> Result<Nv12ConvertedOnTheGpu, VideoError> {
        let slot = self.conversion_slots.get(slot_index).ok_or_else(|| {
            VideoError::Rhi(format!(
                "the RGB→NV12 converter has {} slots, not slot {slot_index}",
                self.conversion_slots.len()
            ))
        })?;
        let cb = slot.command_buffer;
        unsafe {
            self.device
                .reset_command_buffer(cb, vk::CommandBufferResetFlags::empty())?;
            self.device.begin_command_buffer(
                cb,
                &vk::CommandBufferBeginInfo::builder()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )?;
            if let Some(owned) = &source.owned_by_another_process {
                owned.texture.record_acquire_from_foreign_layout(
                    cb,
                    self.compute_queue_family,
                    owned.published_layout,
                    vk::PipelineStageFlags2::ALL_COMMANDS,
                )?;
            }
            self.record_the_conversion(slot, source);
            if let Some(owned) = &source.owned_by_another_process {
                let layout_left_in = VulkanLayout::from(source.rgba_image_layout);
                owned.texture.record_release_to_foreign_layout(
                    cb,
                    self.compute_queue_family,
                    layout_left_in,
                    layout_left_in,
                )?;
            }
            self.device.end_command_buffer(cb)?;
        }

        let converted = TimelineValueOnTheGpu {
            timeline: self.converted_timeline,
            value: self.last_converted_value + 1,
        };
        // The producer's write is waited for on the GPU even when its
        // timeline has already reached it: only a queue's wait makes the
        // write visible to the conversion's reads, which reading the
        // counter on the CPU does not. The wait sits on the compute queue
        // every session on the device shares, so it is only ever for a write
        // whose signal was submitted before the frame naming it was sent:
        // every value a frame names comes from the engine's surface
        // completion timeline, which records a write's value only once the
        // write is submitted
        // (`SurfaceCompletionTimeline::value_for_a_write_being_submitted`),
        // and a run's reply names it only after the run's submission. Such a
        // wait ends with the producer's GPU work, never with the producer's
        // process.
        let waits: Vec<vk::SemaphoreSubmitInfo> = source
            .producers_write
            .into_iter()
            .map(|wait| wait.submit_info(vk::PipelineStageFlags2::ALL_COMMANDS))
            .collect();
        let signals = [converted.submit_info(vk::PipelineStageFlags2::ALL_COMMANDS)];
        let cb_submits = [vk::CommandBufferSubmitInfo::builder()
            .command_buffer(cb)
            .build()];
        let submit = vk::SubmitInfo2::builder()
            .wait_semaphore_infos(&waits)
            .command_buffer_infos(&cb_submits)
            .signal_semaphore_infos(&signals)
            .build();
        unsafe {
            self.codec_device
                .submit_to_queue(self.compute_queue, &[submit], vk::Fence::null())?;
        }
        self.last_converted_value = converted.value;
        Ok(Nv12ConvertedOnTheGpu {
            nv12_view: slot.encode_nv12_color_view,
            converted,
        })
    }

    /// The value every conversion submitted signals, `None` before any.
    pub(crate) fn every_conversion_submitted(&self) -> Option<TimelineValueOnTheGpu> {
        (self.last_converted_value > 0).then_some(TimelineValueOnTheGpu {
            timeline: self.converted_timeline,
            value: self.last_converted_value,
        })
    }

    /// Record the source's barrier, the dispatch into the slot's
    /// compute-output image and the copy into its encode-src image.
    unsafe fn record_the_conversion(
        &self,
        slot: &Nv12ConversionSlot,
        source: &RgbaSourceOfAConversion<'_>,
    ) {
        unsafe {
            let cb = slot.command_buffer;
            // --- Barrier: compute_nv12 UNDEFINED → GENERAL (for compute writes) ---
            // The slot's last conversion read this image and the encode after
            // it read the encode-src one; the submission waits on the GPU for
            // that encode, and the barriers that rewrite the slot's images
            // chain after the wait.
            let barrier_compute_to_general = vk::ImageMemoryBarrier2::builder()
                .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                .src_access_mask(vk::AccessFlags2::empty())
                .dst_stage_mask(vk::PipelineStageFlags2::COMPUTE_SHADER)
                .dst_access_mask(vk::AccessFlags2::SHADER_STORAGE_WRITE)
                .old_layout(vk::ImageLayout::UNDEFINED)
                .new_layout(vk::ImageLayout::GENERAL)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(slot.compute_nv12_image)
                .subresource_range(SINGLE_MIP_SINGLE_LAYER_COLOR_SUBRESOURCE_RANGE);

            // A pool slot can be handed back while an earlier reader's submit
            // is still in flight, so the source's barrier waits on every prior
            // stage and write.
            let source_barrier = source.rgba_source_barrier.map(|barrier| {
                vk::ImageMemoryBarrier2::builder()
                    .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                    .src_access_mask(vk::AccessFlags2::MEMORY_WRITE)
                    .dst_stage_mask(vk::PipelineStageFlags2::COMPUTE_SHADER)
                    .dst_access_mask(vk::AccessFlags2::SHADER_SAMPLED_READ)
                    .old_layout(barrier.published_layout)
                    .new_layout(source.rgba_image_layout.as_vk())
                    .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .image(barrier.rgba_image)
                    .subresource_range(SINGLE_MIP_SINGLE_LAYER_COLOR_SUBRESOURCE_RANGE)
                    .build()
            });
            let barriers_before_the_dispatch = [
                barrier_compute_to_general.build(),
                source_barrier.unwrap_or_default(),
            ];
            let pre_barriers =
                &barriers_before_the_dispatch[..1 + source_barrier.is_some() as usize];
            let pre_dep = vk::DependencyInfo::builder().image_memory_barriers(pre_barriers);
            self.device.cmd_pipeline_barrier2(cb, &pre_dep);

            // --- Bind compute pipeline + descriptors + push constants + dispatch ---
            // Each thread handles a 2x2 luma block, so we need
            // (width/2 + 7) / 8 x (height/2 + 7) / 8 workgroups.
            let group_x = (self.width / 2).div_ceil(8);
            let group_y = (self.height / 2).div_ceil(8);
            self.compute_pipeline.record(
                &self.device,
                cb,
                slot.descriptor_set,
                source.rgba_image_view,
                source.rgba_image_layout,
                slot.luma_view,
                slot.chroma_view,
                PushConstants {
                    resolution: [source.source_width as i32, source.source_height as i32],
                },
                group_x,
                group_y,
            );

            // --- Barriers: compute_nv12 → TRANSFER_SRC, encode_nv12 → TRANSFER_DST ---
            let barrier_compute_to_transfer = vk::ImageMemoryBarrier2::builder()
                .src_stage_mask(vk::PipelineStageFlags2::COMPUTE_SHADER)
                .src_access_mask(vk::AccessFlags2::SHADER_STORAGE_WRITE)
                .dst_stage_mask(vk::PipelineStageFlags2::COPY)
                .dst_access_mask(vk::AccessFlags2::TRANSFER_READ)
                .old_layout(vk::ImageLayout::GENERAL)
                .new_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(slot.compute_nv12_image)
                .subresource_range(SINGLE_MIP_SINGLE_LAYER_COLOR_SUBRESOURCE_RANGE)
                .build();
            let barrier_encode_to_transfer = vk::ImageMemoryBarrier2::builder()
                .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                .src_access_mask(vk::AccessFlags2::empty())
                .dst_stage_mask(vk::PipelineStageFlags2::COPY)
                .dst_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
                .old_layout(vk::ImageLayout::UNDEFINED)
                .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(slot.encode_nv12_image)
                .subresource_range(SINGLE_MIP_SINGLE_LAYER_COLOR_SUBRESOURCE_RANGE)
                .build();
            let copy_barriers = [barrier_compute_to_transfer, barrier_encode_to_transfer];
            let copy_dep = vk::DependencyInfo::builder().image_memory_barriers(&copy_barriers);
            self.device.cmd_pipeline_barrier2(cb, &copy_dep);

            // --- Per-plane vkCmdCopyImage ---
            // Multi-planar copies must specify each plane separately
            // (VUID-vkCmdCopyImage-srcImage-01558). PLANE_0 is full-res luma,
            // PLANE_1 is half-res interleaved chroma.
            let regions = [
                plane_copy_region(vk::ImageAspectFlags::PLANE_0, self.width, self.height),
                plane_copy_region(
                    vk::ImageAspectFlags::PLANE_1,
                    self.width / 2,
                    self.height / 2,
                ),
            ];
            self.device.cmd_copy_image(
                cb,
                slot.compute_nv12_image,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                slot.encode_nv12_image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &regions,
            );

            // --- Barrier: encode_nv12 TRANSFER_DST → VIDEO_ENCODE_SRC ---
            let barrier_encode_to_src = vk::ImageMemoryBarrier2::builder()
                .src_stage_mask(vk::PipelineStageFlags2::COPY)
                .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
                .dst_stage_mask(vk::PipelineStageFlags2::NONE)
                .dst_access_mask(vk::AccessFlags2::empty())
                .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                .new_layout(vk::ImageLayout::VIDEO_ENCODE_SRC_KHR)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(slot.encode_nv12_image)
                .subresource_range(SINGLE_MIP_SINGLE_LAYER_COLOR_SUBRESOURCE_RANGE)
                .build();
            let post_barriers = [barrier_encode_to_src];
            let post_dep = vk::DependencyInfo::builder().image_memory_barriers(&post_barriers);
            self.device.cmd_pipeline_barrier2(cb, &post_dep);
        }
    }
}

fn plane_copy_region(plane: vk::ImageAspectFlags, width: u32, height: u32) -> vk::ImageCopy {
    let plane_subresource = vk::ImageSubresourceLayers {
        aspect_mask: plane,
        mip_level: 0,
        base_array_layer: 0,
        layer_count: 1,
    };
    vk::ImageCopy::builder()
        .src_subresource(plane_subresource)
        .src_offset(vk::Offset3D { x: 0, y: 0, z: 0 })
        .dst_subresource(plane_subresource)
        .dst_offset(vk::Offset3D { x: 0, y: 0, z: 0 })
        .extent(vk::Extent3D {
            width,
            height,
            depth: 1,
        })
        .build()
}

impl Drop for RgbToNv12Converter {
    /// The encoder that owns a converter drops it only once the GPU is done
    /// with its conversions. One dropped on its own before that is left as it
    /// is, never destroyed under the GPU.
    fn drop(&mut self) {
        let every_conversion_done = match self.every_conversion_submitted() {
            None => Ok(Some(std::time::Duration::ZERO)),
            Some(submitted) => submitted.wait_at_most(&self.device, LONGEST_A_TEARDOWN_WAITS),
        };
        if !matches!(every_conversion_done, Ok(Some(_))) {
            tracing::error!(
                "the GPU still holds the RGB→NV12 converter's conversions after \
                 {LONGEST_A_TEARDOWN_WAITS:?}; its resources are left as they are"
            );
            return;
        }
        unsafe {
            self.compute_pipeline.destroy(&self.device);
            for slot in &mut self.conversion_slots {
                slot.destroy(&self.device, &self.allocator);
            }
            if self.command_pool != vk::CommandPool::null() {
                self.device.destroy_command_pool(self.command_pool, None);
            }
            if self.converted_timeline != vk::Semaphore::null() {
                self.device.destroy_semaphore(self.converted_timeline, None);
            }
        }
    }
}

// SAFETY: Vulkan handles are only accessed through &mut self methods.
unsafe impl Send for RgbToNv12Converter {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_push_constants_size() {
        assert_eq!(std::mem::size_of::<PushConstants>(), 8);
    }

    #[test]
    fn test_spirv_embedded() {
        assert!(
            !SHADER_SPIRV.is_empty(),
            "SPIR-V bytecode must not be empty"
        );
        assert!(
            SHADER_SPIRV.len().is_multiple_of(4),
            "SPIR-V size must be multiple of 4"
        );
        // Verify magic number
        let magic = u32::from_le_bytes([
            SHADER_SPIRV[0],
            SHADER_SPIRV[1],
            SHADER_SPIRV[2],
            SHADER_SPIRV[3],
        ]);
        assert_eq!(magic, 0x07230203, "Invalid SPIR-V magic number");
    }
}
