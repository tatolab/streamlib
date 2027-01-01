// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! RHI texture abstraction.
//!
//! `(handle, cached POD)` shape: the handle is
//! `Arc::into_raw(Arc<TextureInner>)`; Clone/Drop refcount it directly.
//!
//! The platform-specific Arc — `HostVulkanTexture` wherever the Vulkan RHI
//! compiles — lives on the private [`TextureInner`] type behind the opaque
//! handle. Engine code
//! reaches them via the [`crate::host_rhi::HostTextureExt`] extension
//! trait.
//!
//! `TextureFormat` and `TextureUsages` are defined in
//! [`streamlib_consumer_rhi`] so subprocess-shape dep graphs can name
//! them without pulling streamlib. They're re-exported from
//! [`crate::core::rhi`] so existing in-tree call sites compile
//! unchanged.

use std::ffi::c_void;
use std::sync::Arc;

use streamlib_consumer_rhi::{TextureFormat, TextureUsages};

/// Platform-specific native handle for cross-framework texture sharing.
///
/// Use this when you need to pass textures to external libraries that can
/// handle multiple platform sharing mechanisms (e.g., pygfx, wgpu-py).
#[derive(Debug, Clone)]
pub enum NativeTextureHandle {
    /// Linux: DMA-BUF file descriptor for GPU memory sharing.
    /// Import via `EGL_EXT_image_dma_buf_import` or Vulkan external memory.
    ///
    /// **The FD is owned by the receiver**: the export mints a fresh one
    /// per call and the [`Texture`] keeps no copy, so nothing else will
    /// ever close it. Close it, or hand it to an API that takes ownership
    /// (`vkImportMemoryFdKHR`, `cudaImportExternalMemory`) — never both,
    /// and never `dup(2)` first expecting someone else to close the
    /// original.
    DmaBuf { fd: i32 },
}

/// Descriptor for creating a texture.
#[derive(Debug, Clone)]
pub struct TextureDescriptor<'a> {
    pub label: Option<&'a str>,
    pub width: u32,
    pub height: u32,
    pub format: TextureFormat,
    pub usage: TextureUsages,
    /// How many mip levels the texture has: 1 for a single image, up to
    /// [`full_mip_chain_level_count`] for a chain halving down to 1x1.
    pub mip_level_count: u32,
    /// Whether the texture is one flat image or the six faces of a cube.
    pub shape: TextureShape,
}

/// What a texture's image is: one flat image, the six square faces of a
/// cube a shader samples by direction, or a volume of `depth` slices a shader
/// samples in three dimensions.
///
/// A cube's faces are its array layers in the order +X, -X, +Y, -Y, +Z, -Z,
/// each with the texture's mip chain, and a pass renders into one face of one
/// level. A volume, such as a color transform's 3D lookup table, has one mip
/// level, and a pass renders into one of its slices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TextureShape {
    #[default]
    Flat,
    Cube,
    Volume {
        depth: u32,
    },
}

impl TextureShape {
    /// How many array layers an image of this shape has: 1 flat, 6 for a
    /// cube, 1 for a volume, whose slices are its depth.
    pub fn array_layer_count(self) -> u32 {
        match self {
            Self::Flat | Self::Volume { .. } => 1,
            Self::Cube => CUBE_FACE_COUNT,
        }
    }

    /// How many 2D images a pass can render into, each through its own view:
    /// 1 flat, a cube's 6 faces, a volume's `depth` slices.
    pub fn drawable_layer_count(self) -> u32 {
        match self {
            Self::Flat => 1,
            Self::Cube => CUBE_FACE_COUNT,
            Self::Volume { depth } => depth,
        }
    }

    /// Whether the image is one flat 2D image, rather than a cube's faces or
    /// a volume's slices.
    pub fn is_flat(self) -> bool {
        matches!(self, Self::Flat)
    }
}

/// The faces of a cube texture, each one array layer.
pub const CUBE_FACE_COUNT: u32 = 6;

/// Whether a texture of this format, level count and shape stays in the
/// process that allocates it: a depth texture is one pass's own attachment,
/// a mip chain or a cube is sampled and filled only by that process's
/// kernels, and a block-compressed texture is only sampled, so none of them
/// takes exportable memory or crosses a process.
pub fn texture_never_crosses_a_process(
    format: TextureFormat,
    mip_level_count: u32,
    shape: TextureShape,
) -> bool {
    format.is_depth() || format.is_block_compressed() || mip_level_count > 1 || !shape.is_flat()
}

/// The number of mip levels in a full chain for a `width` x `height`
/// texture: each level halves the one before, rounding down, until a level
/// is 1x1. That is floor(log2(max(width, height))) + 1, and 1 for a zero
/// extent.
pub fn full_mip_chain_level_count(width: u32, height: u32) -> u32 {
    let largest_side = width.max(height);
    if largest_side == 0 {
        return 1;
    }
    u32::BITS - largest_side.leading_zeros()
}

/// The width and height of mip level `level` of a `width` x `height` texture:
/// each level halves the one before, rounding down, and never below 1.
pub(crate) fn mip_level_extent(width: u32, height: u32, level: u32) -> (u32, u32) {
    let side = |side: u32| (side >> level.min(31)).max(1);
    (side(width), side(height))
}

impl<'a> TextureDescriptor<'a> {
    /// Create a new texture descriptor.
    pub fn new(width: u32, height: u32, format: TextureFormat) -> Self {
        Self {
            label: None,
            width,
            height,
            format,
            usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC,
            mip_level_count: 1,
            shape: TextureShape::Flat,
        }
    }

    /// Make the texture a cube of six `width` x `height` faces, which must be
    /// square.
    pub fn with_cube_faces(mut self) -> Self {
        self.shape = TextureShape::Cube;
        self
    }

    /// Make the texture a volume of `depth` slices, each `width` x `height`,
    /// with one mip level.
    pub fn with_volume_depth(mut self, depth: u32) -> Self {
        self.shape = TextureShape::Volume { depth };
        self
    }

    /// Set how many mip levels the texture has.
    pub fn with_mip_level_count(mut self, mip_level_count: u32) -> Self {
        self.mip_level_count = mip_level_count;
        self
    }

    /// Give the texture a full mip chain, halving down to 1x1.
    pub fn with_full_mip_chain(self) -> Self {
        let mip_level_count = full_mip_chain_level_count(self.width, self.height);
        self.with_mip_level_count(mip_level_count)
    }

    /// Refuse a mip level count or a shape this texture cannot have: no
    /// level at all, more levels than the full chain halving down to 1x1, a
    /// chain or a cube on a multi-planar format, whose planes have neither
    /// levels nor faces of their own, a cube whose faces are not square,
    /// shading rates in anything but one flat image, and a block-compressed
    /// format in anything but a flat image copied into and sampled.
    pub(crate) fn refuse_a_mip_level_count_or_shape_the_texture_cannot_have(
        &self,
    ) -> crate::core::Result<()> {
        let full_chain = full_mip_chain_level_count(self.width, self.height);
        if self.mip_level_count == 0 {
            return Err(crate::core::Error::GpuError(format!(
                "texture {}: a texture has at least one mip level, and this descriptor asks \
                 for 0",
                self.label.unwrap_or("(unlabeled)")
            )));
        }
        if self.mip_level_count > full_chain {
            return Err(crate::core::Error::GpuError(format!(
                "texture {}: a {}x{} texture has at most {full_chain} mip levels, the full \
                 chain halving down to 1x1, and this descriptor asks for {}",
                self.label.unwrap_or("(unlabeled)"),
                self.width,
                self.height,
                self.mip_level_count
            )));
        }
        if self.shape == TextureShape::Cube && self.width != self.height {
            return Err(crate::core::Error::GpuError(format!(
                "texture {}: a cube's faces are square, and this descriptor asks for {}x{} \
                 faces",
                self.label.unwrap_or("(unlabeled)"),
                self.width,
                self.height
            )));
        }
        if self.shape == TextureShape::Cube && self.format.plane_count() != 1 {
            return Err(crate::core::Error::GpuError(format!(
                "texture {}: {} is multi-planar ({} planes), and a cube's faces are \
                 single-plane images",
                self.label.unwrap_or("(unlabeled)"),
                self.format.wire_name(),
                self.format.plane_count()
            )));
        }
        if self.usage.contains(TextureUsages::SHADING_RATE) && !self.shape.is_flat() {
            return Err(crate::core::Error::GpuError(format!(
                "texture {}: shading rates are of the tiles of one picture, and this descriptor \
                 asks for them in a cube or a volume",
                self.label.unwrap_or("(unlabeled)")
            )));
        }
        if self.format.is_block_compressed()
            && !(self.shape.is_flat()
                && TextureUsages::EVERY_USAGE_A_BLOCK_COMPRESSED_TEXTURE_MAY_CARRY
                    .contains(self.usage))
        {
            return Err(crate::core::Error::GpuError(format!(
                "texture {}: {} is block-compressed, and a block-compressed texture is one flat \
                 image that is copied into and sampled; nothing renders into it or writes it as \
                 a storage image",
                self.label.unwrap_or("(unlabeled)"),
                self.format.wire_name()
            )));
        }
        if let TextureShape::Volume { depth } = self.shape {
            if depth == 0 {
                return Err(crate::core::Error::GpuError(format!(
                    "texture {}: a volume has at least one slice, and this descriptor asks for 0",
                    self.label.unwrap_or("(unlabeled)")
                )));
            }
            if self.mip_level_count != 1 || self.format.plane_count() != 1 {
                return Err(crate::core::Error::GpuError(format!(
                    "texture {}: a volume is one single-plane mip level, and this descriptor asks \
                     for {} levels of {}",
                    self.label.unwrap_or("(unlabeled)"),
                    self.mip_level_count,
                    self.format.wire_name()
                )));
            }
        }
        if self.mip_level_count > 1 && self.format.plane_count() != 1 {
            return Err(crate::core::Error::GpuError(format!(
                "texture {}: {} is multi-planar ({} planes), and a multi-planar texture has \
                 one mip level; this descriptor asks for {}",
                self.label.unwrap_or("(unlabeled)"),
                self.format.wire_name(),
                self.format.plane_count(),
                self.mip_level_count
            )));
        }
        Ok(())
    }

    /// Refuse more than one mip level, a cube, or a block-compressed format
    /// for a texture shared across processes or APIs, naming the path that
    /// shares it: an importer sees the pixels of one flat image, so a texture
    /// shared that way has one level and one layer.
    pub(crate) fn refuse_what_no_shared_texture_can_be(
        &self,
        sharing_path: &str,
    ) -> crate::core::Result<()> {
        if self.shape == TextureShape::Cube {
            return Err(crate::core::Error::GpuError(format!(
                "texture {}: is a cube, and a texture shared across processes or APIs \
                 ({sharing_path}) is one flat image; cubes are device-local textures",
                self.label.unwrap_or("(unlabeled)")
            )));
        }
        if self.format.is_block_compressed() {
            return Err(crate::core::Error::GpuError(format!(
                "texture {}: {} is block-compressed, and a texture shared across processes or \
                 APIs ({sharing_path}) holds pixels an importer reads; block-compressed \
                 textures are device-local",
                self.label.unwrap_or("(unlabeled)"),
                self.format.wire_name()
            )));
        }
        if self.mip_level_count > 1 {
            return Err(crate::core::Error::GpuError(format!(
                "texture {}: asks for {} mip levels, and a texture shared across processes or \
                 APIs ({sharing_path}) has one level; mip chains are on device-local textures",
                self.label.unwrap_or("(unlabeled)"),
                self.mip_level_count
            )));
        }
        Ok(())
    }

    /// Set the label for debugging.
    pub fn with_label(mut self, label: &'a str) -> Self {
        self.label = Some(label);
        self
    }

    /// Set the usage flags.
    pub fn with_usage(mut self, usage: TextureUsages) -> Self {
        self.usage = usage;
        self
    }
}

/// Rich data backing a [`Texture`], held behind the opaque handle.
///
/// Holds the platform-specific Arc the engine RHI and surface adapters
/// need (the raw `VkImage` and its allocation).
pub(crate) struct TextureInner {
    pub(crate) inner: Arc<crate::vulkan::rhi::HostVulkanTexture>,
}

impl TextureInner {
    /// Texture width in pixels.
    pub(crate) fn width(&self) -> u32 {
        self.inner.width()
    }

    /// Texture height in pixels.
    pub(crate) fn height(&self) -> u32 {
        self.inner.height()
    }

    /// Texture format.
    pub(crate) fn format(&self) -> TextureFormat {
        self.inner.format()
    }

    /// How many mip levels the texture has.
    pub(crate) fn mip_level_count(&self) -> u32 {
        self.inner.mip_level_count()
    }

    /// Whether the texture is flat or a cube of six faces.
    pub(crate) fn shape(&self) -> TextureShape {
        self.inner.shape()
    }

    /// Whether a recorded copy may read this texture (Vulkan:
    /// TRANSFER_SRC usage; the non-Vulkan backends do not usage-gate
    /// copies).
    pub(crate) fn supports_transfer_read(&self) -> bool {
        self.inner.supports_transfer_read()
    }

    /// Whether the texture was created for at least `usage`, every usage
    /// it names.
    pub(crate) fn was_created_for(&self, usage: TextureUsages) -> bool {
        self.inner.was_created_for(usage)
    }

    /// Whether a kernel may bind this texture as a sampled image (Vulkan:
    /// SAMPLED usage).
    pub(crate) fn supports_sampled_read(&self) -> bool {
        self.inner.supports_sampled_read()
    }

    /// Whether a compute kernel may write this texture as a storage image
    /// (Vulkan: STORAGE usage).
    pub(crate) fn supports_storage_write(&self) -> bool {
        self.inner.supports_storage_write()
    }

    /// Whether a recorded copy may write this texture (Vulkan:
    /// TRANSFER_DST usage; the non-Vulkan backends do not usage-gate
    /// copies).
    pub(crate) fn supports_transfer_write(&self) -> bool {
        self.inner.supports_transfer_write()
    }
}

/// Platform-agnostic texture wrapper.
///
/// The platform-specific [`TextureInner`] is hidden behind the opaque
/// `handle`; engine-internal callers reach it through the
/// [`crate::host_rhi::HostTextureExt`] extension trait. Clone bumps the
/// `Arc<TextureInner>` strong count and Drop decrements it.
pub struct Texture {
    /// Opaque handle to the host's `Arc<TextureInner>` (produced by
    /// `Arc::into_raw`).
    pub(crate) handle: *const c_void,
    /// Cached width (queried once at construction).
    pub(crate) width_cached: u32,
    /// Cached height (queried once at construction).
    pub(crate) height_cached: u32,
    /// Cached pixel format `#[repr(u32)]` discriminant. Read back via
    /// [`Texture::format`] which round-trips through the well-defined
    /// `repr(u32)` mapping.
    pub(crate) format_raw: u32,
    /// Reserved padding (keeps total size at 32 bytes for a clean
    /// 8-byte-aligned shape; zero today, never read).
    pub(crate) _padding: u32,
}

// SAFETY: `handle` points at an `Arc<TextureInner>` whose interior is
// Send+Sync, as `HostVulkanTexture` is.
unsafe impl Send for Texture {}
unsafe impl Sync for Texture {}

impl Texture {
    /// Construct from a fully-populated [`TextureInner`]. Engine-only;
    /// surface adapters and RHI helpers reach this through
    /// [`crate::host_rhi::HostTextureExt::from_vulkan`].
    pub(crate) fn from_inner(inner: TextureInner) -> Self {
        let width = inner.width();
        let height = inner.height();
        let format = inner.format();
        let arc = Arc::new(inner);
        Self::from_arc_into_raw(arc, width, height, format)
    }

    /// Internal helper: leak an initial Arc strong count via
    /// `Arc::into_raw`, capture the host-mode vtable, and build the
    /// `(handle, vtable, POD)` shape.
    pub(crate) fn from_arc_into_raw(
        arc: Arc<TextureInner>,
        width: u32,
        height: u32,
        format: TextureFormat,
    ) -> Self {
        let handle = Arc::into_raw(arc) as *const c_void;
        Self {
            handle,
            width_cached: width,
            height_cached: height,
            format_raw: format as u32,
            _padding: 0,
        }
    }

    /// Engine-internal borrow of the owned [`TextureInner`].
    pub(crate) fn host_inner(&self) -> &TextureInner {
        // SAFETY: `self.handle` is `Arc::into_raw(Arc<TextureInner>)`
        // (see `from_arc_into_raw`). The leaked strong count keeps the
        // `TextureInner` alive at least until `Drop` runs.
        unsafe { &*(self.handle as *const TextureInner) }
    }

    /// Texture width in pixels. Cached at construction; pure field read.
    pub fn width(&self) -> u32 {
        self.width_cached
    }

    /// Texture height in pixels. Cached at construction; pure field read.
    pub fn height(&self) -> u32 {
        self.height_cached
    }

    /// Texture format. Cached at construction; pure field read with
    /// no plugin ABI dispatch.
    pub fn format(&self) -> TextureFormat {
        TextureFormat::from_cached_repr_value(self.format_raw)
    }

    /// How many mip levels the texture has: 1 for a single image, more for
    /// a device-local texture created with a chain. Engine-internal: reads
    /// the host's `TextureInner` directly, which panics for a cdylib caller.
    pub fn mip_level_count(&self) -> u32 {
        self.host_inner().mip_level_count()
    }

    /// Whether the texture is one flat image or a cube of six faces, each
    /// with the texture's mip chain. Engine-internal: reads the host's
    /// `TextureInner` directly, which panics for a cdylib caller.
    pub fn shape(&self) -> TextureShape {
        self.host_inner().shape()
    }

    /// Whether the texture stays in the process that allocates it, as
    /// [`texture_never_crosses_a_process`] answers for its format, level
    /// count and shape. Engine-internal, as [`Self::shape`].
    pub fn never_crosses_a_process(&self) -> bool {
        texture_never_crosses_a_process(self.format(), self.mip_level_count(), self.shape())
    }

    /// Whether a recorded copy may read this texture (Vulkan:
    /// TRANSFER_SRC usage; the non-Vulkan backends do not usage-gate
    /// copies). Engine-internal: reads the host's `TextureInner`
    /// directly, which panics for a cdylib caller.
    pub fn supports_transfer_read(&self) -> bool {
        self.host_inner().supports_transfer_read()
    }

    /// Whether the texture was created for at least `usage`, every usage
    /// it names. Engine-internal: reads the host's `TextureInner` directly,
    /// which panics for a cdylib caller.
    pub fn was_created_for(&self, usage: TextureUsages) -> bool {
        self.host_inner().was_created_for(usage)
    }

    /// Whether a kernel may bind this texture as a sampled image (Vulkan:
    /// SAMPLED usage). Engine-internal: reads the host's `TextureInner`
    /// directly, which panics for a cdylib caller.
    pub fn supports_sampled_read(&self) -> bool {
        self.host_inner().supports_sampled_read()
    }

    /// Whether a compute kernel may write this texture as a storage image
    /// (Vulkan: STORAGE usage). Engine-internal: reads the host's
    /// `TextureInner` directly, which panics for a cdylib caller.
    pub fn supports_storage_write(&self) -> bool {
        self.host_inner().supports_storage_write()
    }

    /// Whether a recorded copy may write this texture (Vulkan:
    /// TRANSFER_DST usage; the non-Vulkan backends do not usage-gate
    /// copies). Engine-internal: reads the host's `TextureInner`
    /// directly, which panics for a cdylib caller.
    pub fn supports_transfer_write(&self) -> bool {
        self.host_inner().supports_transfer_write()
    }

    /// Get the platform-native sharing handle for this texture.
    ///
    /// Returns the appropriate handle type for the current platform:
    /// - Linux: `DmaBuf { fd }` — adapters export DMA-BUF FDs to a
    ///   different GPU API (CUDA, OpenGL, downstream IPC) without
    ///   touching host-internal `TextureInner` layout. The fd is freshly
    ///   minted and its ownership transfers to the caller, who must close
    ///   it or hand it to an import that dups on receipt; the texture
    ///   keeps no copy and will not close it (#1880).
    ///
    /// Returns `None` if no sharing handle is available (no Vulkan
    /// backing, export failed, or the platform doesn't expose one).
    pub fn native_handle(&self) -> Option<NativeTextureHandle> {
        #[cfg(target_os = "linux")]
        {
            if self.handle.is_null() {
                return None;
            }
            use crate::host_rhi::HostTextureExt;
            match self.vulkan_inner().export_dma_buf_fd() {
                Ok(fd) => Some(NativeTextureHandle::DmaBuf { fd }),
                Err(_) => None,
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            None
        }
    }
}

// Privileged Host-flavor accessors (`from_vulkan`, `vulkan_inner`)
// live on the [`crate::host_rhi::HostTextureExt`] extension
// trait — type-system-enforced boundary so the SDK's public inherent
// impl stays Host-free. Engine RHI helpers and in-tree adapters
// `use crate::host_rhi::HostTextureExt;` to surface them.

impl Clone for Texture {
    fn clone(&self) -> Self {
        if !self.handle.is_null() {
            // SAFETY: `handle` is `Arc::into_raw(Arc<TextureInner>)`
            // (see `from_arc_into_raw`); balanced by the Drop impl below.
            unsafe {
                Arc::increment_strong_count(self.handle as *const TextureInner);
            }
        }
        Self {
            handle: self.handle,
            width_cached: self.width_cached,
            height_cached: self.height_cached,
            format_raw: self.format_raw,
            _padding: 0,
        }
    }
}

impl Texture {
    /// Number of `Texture` handles sharing this texture's host `Arc`.
    /// Engine-internal — a lease-aware pool reads it to tell whether a holder
    /// in this process still has the slot.
    pub(crate) fn strong_count(&self) -> usize {
        // SAFETY: `handle` is `Arc::into_raw(Arc<TextureInner>)` (see
        // `from_arc_into_raw`), its count held until Drop.
        unsafe {
            super::leaked_arc_strong_count::strong_count_of_leaked_arc::<TextureInner>(self.handle)
        }
    }
}

impl Drop for Texture {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // SAFETY: matched with the `Arc::into_raw` in
            // `from_arc_into_raw` and any `Clone` increment.
            unsafe {
                Arc::decrement_strong_count(self.handle as *const TextureInner);
            }
        }
    }
}

impl std::fmt::Debug for Texture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Texture")
            .field("width", &self.width_cached)
            .field("height", &self.height_cached)
            .field("format", &self.format())
            .finish()
    }
}

/// The wire names of `usage`'s flags, in a fixed order.
pub(crate) fn texture_usages_to_wire(usage: TextureUsages) -> Vec<String> {
    let mut out = Vec::new();
    if usage.contains(TextureUsages::COPY_SRC) {
        out.push("copy_src".to_string());
    }
    if usage.contains(TextureUsages::COPY_DST) {
        out.push("copy_dst".to_string());
    }
    if usage.contains(TextureUsages::TEXTURE_BINDING) {
        out.push("texture_binding".to_string());
    }
    if usage.contains(TextureUsages::STORAGE_BINDING) {
        out.push("storage_binding".to_string());
    }
    if usage.contains(TextureUsages::RENDER_ATTACHMENT) {
        out.push("render_attachment".to_string());
    }
    if usage.contains(TextureUsages::DEPTH_ATTACHMENT) {
        out.push("depth_attachment".to_string());
    }
    if usage.contains(TextureUsages::SHADING_RATE) {
        out.push("shading_rate".to_string());
    }
    out
}

// =============================================================================
// Layout regression tests
// =============================================================================

#[cfg(all(test, target_pointer_width = "64"))]
mod layout_tests {
    use super::*;

    /// Compile-time witness that `Texture` is Send + Sync.
    #[test]
    fn texture_is_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<Texture>();
    }
}
