// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Render Hardware Interface (RHI) - Platform-agnostic GPU abstraction.

pub mod blitter;
mod blocks_of_every_mip_level;
#[cfg(test)]
mod blocks_of_every_mip_level_tests;
mod buffer;
mod color_converter;
#[cfg(test)]
mod color_converter_ten_bit_tests;
pub(crate) mod command_buffer;
pub(crate) mod command_queue;
mod compute_kernel;
mod device;
mod external_handle;
mod graphics_kernel;
mod host_timeline_semaphore;
mod index_range;
mod kernel_binding_names;
#[cfg(test)]
mod kernel_binding_sampler_choice_tests;
pub(crate) mod leaked_arc_strong_count;
mod meshes_named_in_a_vertex_buffer;
mod pixel_buffer;
mod pixel_buffer_pool;
mod pixel_buffer_ref;
mod pixel_planes_within_one_allocation;
#[cfg(test)]
mod pixel_planes_within_one_allocation_p010_tests;
#[cfg(all(test, target_os = "linux"))]
pub(crate) mod plane_fd_under_test;
mod ray_tracing_kernel;
mod sampler_descriptor;
mod shader_specialization_constants;
#[cfg(test)]
mod shader_specialization_constants_tests;
mod slang_shader_source_compiler;
mod spirv_counting_in_a_storage_buffer;
mod spirv_counting_the_rays_it_traces;
#[cfg(test)]
mod spirv_counting_the_rays_it_traces_tests;
#[cfg(test)]
pub(crate) mod spirv_module_rewriting_for_tests;
mod spirv_set_0_variables;
mod spirv_telling_numbers;
mod storage_buffers_no_shader_writes;
#[cfg(test)]
mod storage_buffers_no_shader_writes_tests;
mod tensor_storage_buffer_layout;
pub(crate) mod texture;
mod texture_readback;
mod tone_mapper;
pub(crate) mod uniform_block_sizes;

pub use crate::vulkan::rhi::{
    TEXTURE_FORMATS_THE_IMAGE_TO_IMAGE_KERNEL_SAMPLES_AS_STORED,
    texture_format_the_image_to_image_kernel_samples, the_image_to_image_kernel_samples_as_stored,
};
pub use blitter::RhiBlitter;
pub(crate) use blocks_of_every_mip_level::BlocksOfEveryMipLevel;
pub use buffer::{Buffer, BufferUsages};
pub use color_converter::{
    COLOR_CONVERTER_PUSH_CONSTANT_SIZE, ColorConverterPushConstants, RhiColorConverter,
    RhiColorConverterInner, SourceLayoutInfo, pixel_format_color_kind,
};
pub use command_buffer::CommandBuffer;
pub use command_queue::RhiCommandQueue;
pub(crate) use compute_kernel::reconcile_compute_binding_declarations;
pub use compute_kernel::{
    ComputeBindingDeclaration, ComputeBindingKind, ComputeBindingSpec, ComputeKernelDescriptor,
    SurfaceBoundKernelBindingKind, derive_bindings_from_spirv,
};
pub use device::GpuDevice;
pub(crate) use device::GpuQueueSubmissionsSnapshot;
pub use external_handle::{RhiExternalHandle, RhiPixelBufferExport, RhiPixelBufferImport};
pub(crate) use graphics_kernel::reconcile_graphics_binding_declarations;
pub use graphics_kernel::{
    AttachmentFormats, BlendFactor, BlendOp, ColorBlendAttachment, ColorBlendState, ColorWriteMask,
    CullMode, DepthCompareOp, DepthStencilState, DrawCall, DrawIndexedCall, FrontFace,
    GraphicsBindingDeclaration, GraphicsBindingKind, GraphicsBindingSpec, GraphicsDynamicState,
    GraphicsKernelDescriptor, GraphicsPipelineState, GraphicsPushConstants, GraphicsShaderStage,
    GraphicsShaderStageFlags, GraphicsStage, IndexType, MultisampleState,
    PIXELS_ACROSS_A_TILE_OF_ONE_SHADING_RATE, PolygonMode, PrimitiveTopology, RasterizationState,
    ScissorRect, VertexAttributeFormat, VertexInputAttribute, VertexInputBinding, VertexInputRate,
    VertexInputState, Viewport, derive_bindings_from_spirv_multistage,
};
pub use host_timeline_semaphore::HostTimelineSemaphore;
pub use index_range::IndexRange;
pub(crate) use kernel_binding_names::reflect_spirv_without_what_rspirv_refuses;
pub(crate) use kernel_binding_names::{
    KernelShaderStageMask, quote_declared_shader_binding_names, quote_shader_stage_names,
};
pub(crate) use kernel_binding_names::{
    refuse_a_binding_the_shader_left_unnamed, refuse_a_descriptor_set_other_than_set_0,
    refuse_one_binding_name_that_identifies_two_slots,
    refuse_one_binding_slot_two_stages_size_differently,
    refuse_one_binding_slot_two_stages_spell_differently, resource_count_of_binding,
};
pub(crate) use meshes_named_in_a_vertex_buffer::{
    MeshesNamedInAVertexBuffer, MeshesOfADraw, StretchOfOneMesh,
};
pub use pixel_buffer::PixelBuffer;
pub use pixel_buffer_pool::{
    PixelBufferDescriptor, PixelBufferPoolSlotId, PublishedPixelBufferFrameId,
    pool_slot_key_of_surface_id, published_frame_id_of_pool_slot,
    split_pool_slot_and_frame_generation,
};
pub use pixel_planes_within_one_allocation::PixelPlanesWithinOneAllocation;
pub(crate) use ray_tracing_kernel::ray_tracing_spirv_type_to_kind;
pub(crate) use ray_tracing_kernel::reconcile_ray_tracing_binding_declarations;
pub use ray_tracing_kernel::{
    RayTracingBindingDeclaration, RayTracingBindingKind, RayTracingBindingSpec,
    RayTracingKernelDescriptor, RayTracingPushConstants, RayTracingShaderGroup,
    RayTracingShaderStage, RayTracingShaderStageFlags, RayTracingStage,
    derive_ray_tracing_bindings_from_spirv_multistage, ray_tracing_stages_covered_by,
    validate_shader_groups,
};
pub(crate) use sampler_descriptor::apply_kernel_binding_sampler_choices;
pub use sampler_descriptor::{
    KernelBindingSamplerChoice, SamplerAddressMode, SamplerAnisotropy, SamplerBorderColor,
    SamplerDescriptor, SamplerFilter, SamplerMipmapMode,
};
pub use shader_specialization_constants::{
    ShaderSpecializationConstant, ShaderSpecializationValue,
};
pub(crate) use shader_specialization_constants::{
    ShaderSpecializationData, refuse_an_array_sized_by_a_specialization_constant,
    refuse_specialization_constants_the_shader_does_not_take,
};
pub use slang_shader_source_compiler::{
    DEFAULT_SHADER_ENTRY_POINT, ShaderCompilationBackend, ShaderCompilationTargetStage,
    SlangShaderSourceCompiler,
};
pub(crate) use spirv_counting_in_a_storage_buffer::{
    BINDING_OF_THE_COUNTS, DESCRIPTOR_SET_OF_THE_COUNTS,
};
pub(crate) use spirv_counting_the_rays_it_traces::spirv_counting_the_rays_it_traces;
pub(crate) use spirv_telling_numbers::{
    COUNTED_OF_A_NUMBER_TOLD, MOST_NUMBERS_A_SHADER_TELLS, SpirvAddingUpWhatItTells,
    spirv_adding_up_what_it_tells, spirv_without_what_it_prints,
};
pub(crate) use storage_buffers_no_shader_writes::storage_buffers_declared_never_written_in_set_0;
pub use tensor_storage_buffer_layout::{TensorElementType, TensorStorageBufferLayout};
pub use tone_mapper::ToneMapperFinalTextureLayouts;
pub use tone_mapper::{
    RhiToneMapper, TONE_MAPPER_PUSH_CONSTANT_SIZE, ToneCurveId, ToneMapperPushConstants,
};
// Note: RhiPixelBufferPool is intentionally not exported - use GpuContext::acquire_pixel_buffer()
pub(crate) use pixel_buffer_pool::RhiPixelBufferPool;
pub use pixel_buffer_ref::PixelBufferRef;
// PixelFormat / TextureFormat / TextureUsages / VulkanLayout are
// defined in the `streamlib-consumer-rhi` crate so subprocess-shape dep
// graphs can reach them without pulling streamlib. Re-exported here for
// in-tree call sites (`crate::core::rhi::PixelFormat` keeps working).
//
// `VulkanLayout` is the typed `VkImageLayout` value used by
// `TextureRegistration` and surface-share's cross-process layout
// coordination (#633). In-tree consumers reach it via this re-export
// rather than depending on `streamlib-consumer-rhi` directly.
pub use streamlib_consumer_rhi::{PixelFormat, TextureFormat, TextureUsages, VulkanLayout};
pub(crate) use texture::texture_usages_to_wire;
pub use texture::{
    CUBE_FACE_COUNT, NativeTextureHandle, Texture, TextureDescriptor, TextureShape,
    full_mip_chain_level_count, texture_never_crosses_a_process,
};
pub use texture_readback::{
    ReadbackTicket, TextureReadback, TextureReadbackDescriptor, TextureReadbackError,
    TextureSourceLayout,
};
