// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestAcquireImage {
    /// Texture format identifier. Lowercase snake-case names: bgra8_unorm,
    /// bgra8_unorm_srgb, rgba8_unorm, rgba8_unorm_srgb. The host
    /// backs this with a render-target-capable VkImage allocated via
    /// VK_EXT_image_drm_format_modifier and a tiled DRM modifier picked
    /// from the EGL `external_only=FALSE` list — the resulting DMA-BUF can
    /// be imported by the consumer as a GL_TEXTURE_2D color attachment.
    /// Returns an error when the EGL probe didn't find an RT-capable modifier
    /// for `format` (no fallback to LINEAR — sampler-only on NVIDIA, see
    /// NVIDIA EGL's sampler-only linear DMA-BUFs).
    /// Internal host primitive — surface adapters (streamlib-adapter-vulkan /
    /// -opengl / -skia) use this on customers' behalf; customers never invoke
    /// acquire_image directly.
    pub(crate) format: String,

    /// Pixel height of the image.
    pub(crate) height: u32,

    /// Correlates request with response. UUID string.
    pub(crate) request_id: String,

    /// Pixel width of the image.
    pub(crate) width: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestAcquirePixelBuffer {
    /// Pixel format identifier (e.g. bgra32, nv12_video_range, gray8).
    pub(crate) format: String,

    /// Pixel height of the buffer.
    pub(crate) height: u32,

    /// Correlates request with response. UUID string.
    pub(crate) request_id: String,

    /// Pixel width of the buffer.
    pub(crate) width: u32,
}

/// Acquire a tensor storage buffer: engine-owned memory of a declared shape and
/// element type, named by surface id and importable by CUDA.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestAcquireStorageBuffer {
    /// Element type: float32, float16, uint8 or int32.
    pub(crate) dtype: String,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) node_output_pool: Option<EscalateRequestNodeOutputPool>,

    /// Correlates request with response. UUID string.
    pub(crate) request_id: String,

    /// Dimensions, outermost first; contiguous row-major, every one non-zero.
    pub(crate) shape: Vec<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestAcquireTexture {
    /// Texture format identifier: a `TextureFormat` wire name, such as
    /// rgba8_unorm, r32_float or nv12.
    pub(crate) format: String,

    /// Pixel height of the texture.
    pub(crate) height: u32,

    /// How many mip levels the texture has; absent means 1. A chain stays in
    /// the parent, where kernels sample it and `fill_mip_chain` fills it, so
    /// it is never checked out and never comes from a node output pool.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) mip_level_count: Option<u32>,

    /// How many slices a `volume` texture has, each `width` x `height`; absent
    /// for every other shape, and required for a volume.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) depth: Option<u32>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) node_output_pool: Option<EscalateRequestNodeOutputPool>,

    /// Whether a frame program copies into the texture, as a node lands the
    /// frames of a live input into it: counted under a limit of its own
    /// rather than the node's other one-offs'. Absent means false. A flat
    /// texture of one level from no node output pool only.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) copied_into_by_a_frame_program: bool,

    /// Whether the node never publishes the texture, so no other process
    /// imports it: on Linux it takes device-local memory with no export, and
    /// the node's CPU and CUDA reads and writes go through its staging as any
    /// texture's do. Absent means false. From no node output pool only.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) stays_in_the_node: bool,

    /// Correlates request with response. UUID string.
    pub(crate) request_id: String,

    /// Whether the texture is one flat image, a cube's six square faces, or a
    /// volume of `depth` slices; absent means flat. A cube or a volume stays in
    /// the parent, like a chain: kernels render into its faces or slices and
    /// sample it, and it never comes from a node output pool.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) texture_shape: Option<EscalateRequestAcquireTextureShape>,

    /// Usage flags the texture must support. Non-empty array of lowercase
    /// snake-case tokens drawn from: copy_src, copy_dst, texture_binding,
    /// storage_binding, render_attachment. Host validates — unknown tokens
    /// return an error response.
    pub(crate) usage: Vec<String>,

    /// Pixel width of the texture.
    pub(crate) width: u32,
}

/// What an acquired texture's image is: one flat image, the six square
/// faces of a cube, in the order +X, -X, +Y, -Y, +Z, -Z, or a volume of
/// slices a shader samples in three dimensions.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(crate) enum EscalateRequestAcquireTextureShape {
    #[serde(rename = "flat")]
    Flat,

    #[serde(rename = "cube")]
    Cube,

    #[serde(rename = "volume")]
    Volume,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestNodeOutputPool {
    /// The pool's name, minted by the helper's ring; acquires under one key
    /// share one pool, scoped to the helper that sent them.
    pub(crate) pool_key: String,

    /// How many slots the pool rotates through before reusing one nobody
    /// holds — how many publishes an unclaimed frame stays resolvable for.
    pub(crate) rotation_depth: u32,
}
