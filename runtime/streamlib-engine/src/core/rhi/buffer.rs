// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One formatless GPU buffer and the uses it was created for.
//!
//! `(handle, cached POD)` shape — the handle is
//! `Arc::into_raw(Arc<HostVulkanBuffer>)`; Clone/Drop refcount it directly.
//!
//! Sibling of [`PixelBuffer`](super::PixelBuffer) for callers that
//! have raw bytes rather than formatted pixel data — V4L2-shape capture
//! frames pre-conversion, audio→GPU compute inputs, tensors, uniforms,
//! vertices and indices. Exposes byte size, usages and a mapped pointer
//! only; no pixel-shaped getters.

#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::core::context::texture_pools_and_rings::surface_completion_timeline::SurfaceCompletionTimeline;
use crate::core::{Error, Result};
#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::ffi::c_void;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::sync::{Arc, Weak};

/// What a [`Buffer`] may be used as, fixed when it is allocated. A binding
/// site refuses a buffer whose usages lack the role it binds it in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct BufferUsages(u32);

impl BufferUsages {
    pub const NONE: Self = Self(0);
    /// Can be copied from.
    pub const COPY_SRC: Self = Self(1 << 0);
    /// Can be copied to.
    pub const COPY_DST: Self = Self(1 << 1);
    /// Can be bound as a shader storage buffer.
    pub const STORAGE: Self = Self(1 << 2);
    /// Can be bound as a uniform buffer.
    pub const UNIFORM: Self = Self(1 << 3);
    /// Can be bound as a vertex buffer.
    pub const VERTEX: Self = Self(1 << 4);
    /// Can be bound as an index buffer.
    pub const INDEX: Self = Self(1 << 5);

    /// Whether every usage in `other` is in `self`.
    pub fn contains(&self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }
}

impl std::ops::BitOr for BufferUsages {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl std::fmt::Display for BufferUsages {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<&str> = [
            (Self::COPY_SRC, "copy_src"),
            (Self::COPY_DST, "copy_dst"),
            (Self::STORAGE, "storage"),
            (Self::UNIFORM, "uniform"),
            (Self::VERTEX, "vertex"),
            (Self::INDEX, "index"),
        ]
        .into_iter()
        .filter(|(usage, _)| self.contains(*usage))
        .map(|(_, name)| name)
        .collect();
        if names.is_empty() {
            f.write_str("none")
        } else {
            f.write_str(&names.join(" | "))
        }
    }
}

/// One formatless GPU buffer, with the usages it was allocated for.
///
/// Allocation rides the Vulkan RHI path, on Linux and macOS. A kernel binds
/// it in any role its [`BufferUsages`] grant — storage, uniform, vertex or
/// index — and refuses it, by name, in a role they don't.
///
/// Layout-stable: every field is either a primitive or an opaque
/// pointer. Engine-internal callers reach the underlying
/// `Arc<HostVulkanBuffer>` via [`Self::host_inner`].
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[repr(C)]
pub struct Buffer {
    /// Opaque handle to the host's `Arc<HostVulkanBuffer>` (produced
    /// by `Arc::into_raw`).
    pub(crate) handle: *const c_void,
    /// Cached byte size (captured at construction).
    pub(crate) byte_size_cached: u64,
    /// Cached persistently-mapped CPU pointer. Stable for the
    /// buffer's lifetime for HOST_VISIBLE allocations; null for
    /// DEVICE_LOCAL ones, geometry buffers and DMA-BUF imports without
    /// HOST_VISIBLE among them.
    pub(crate) mapped_ptr_cached: *mut u8,
}

// SAFETY: `handle` points at an `Arc<HostVulkanBuffer>` whose interior
// is Send+Sync (the underlying VMA allocation is). Refcount management
// crosses the cdylib boundary through the vtable but Arc bookkeeping
// runs in host-compiled code regardless. `mapped_ptr_cached` is either
// null or a persistently-mapped pointer the host's VMA allocator
// guarantees stable for the buffer's lifetime.
#[cfg(any(target_os = "linux", target_os = "macos"))]
unsafe impl Send for Buffer {}
#[cfg(any(target_os = "linux", target_os = "macos"))]
unsafe impl Sync for Buffer {}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl Buffer {
    /// Allocate a HOST_VISIBLE, persistently mapped buffer of `byte_size`
    /// bytes for `usages`, which also always carry the copies that fill and
    /// read it back.
    pub fn new_host_visible(
        device: &Arc<crate::vulkan::rhi::HostVulkanDevice>,
        byte_size: u64,
        usages: BufferUsages,
    ) -> Result<Self> {
        let inner =
            crate::vulkan::rhi::HostVulkanBuffer::new_host_visible_for(device, byte_size, usages)?;
        Ok(Self::from_arc_into_raw(Arc::new(inner)))
    }

    /// Allocate a buffer of `byte_size` bytes for `usages` that draws read
    /// geometry from: in DEVICE_LOCAL memory with no host mapping, never
    /// exported, and filled through GPU copies.
    pub fn new_geometry(
        device: &Arc<crate::vulkan::rhi::HostVulkanDevice>,
        byte_size: u64,
        usages: BufferUsages,
    ) -> Result<Self> {
        let inner =
            crate::vulkan::rhi::HostVulkanBuffer::new_geometry_for(device, byte_size, usages)?;
        Ok(Self::from_arc_into_raw(Arc::new(inner)))
    }

    /// Wrap an externally-allocated `Arc<HostVulkanBuffer>` as a `Buffer`;
    /// its usages are the ones it was created with.
    pub fn from_host_vulkan_buffer(inner: Arc<crate::vulkan::rhi::HostVulkanBuffer>) -> Self {
        Self::from_arc_into_raw(inner)
    }

    /// Internal helper: leak an initial Arc strong count via
    /// `Arc::into_raw`, capture POD fields, resolve the host-mode
    /// vtable.
    pub(crate) fn from_arc_into_raw(inner: Arc<crate::vulkan::rhi::HostVulkanBuffer>) -> Self {
        let byte_size = inner.size();
        let mapped_ptr = inner.mapped_ptr();
        let handle = Arc::into_raw(inner) as *const c_void;
        Self {
            handle,
            byte_size_cached: byte_size,
            mapped_ptr_cached: mapped_ptr,
        }
    }

    /// Engine-internal borrow of the host-owned `HostVulkanBuffer`.
    ///
    /// **Panics if called from cdylib code** for the same reason
    /// [`super::Texture::host_inner`] does.
    pub(crate) fn host_inner(&self) -> &crate::vulkan::rhi::HostVulkanBuffer {
        // SAFETY: `self.handle` is `Arc::into_raw(Arc<HostVulkanBuffer>)`
        // (see `from_arc_into_raw`). The leaked strong count keeps the
        // `HostVulkanBuffer` alive at least until `Drop` runs.
        unsafe { &*(self.handle as *const crate::vulkan::rhi::HostVulkanBuffer) }
    }

    /// What this buffer may be bound as. Read from the host-owned buffer, so,
    /// like [`Self::host_inner`], it panics if called from cdylib code — and
    /// `Debug` leaves it out for that reason.
    pub fn usages(&self) -> BufferUsages {
        self.host_inner().buffer_usages()
    }

    /// Whether another process may import this buffer's memory. Read from
    /// the host-owned buffer, so, like [`Self::host_inner`], it panics if
    /// called from cdylib code.
    pub(crate) fn may_cross_a_process(&self) -> bool {
        self.host_inner().may_cross_a_process()
    }

    /// The timeline every batch binding this buffer signals as it completes,
    /// where it carries one, as a tensor another process imports does on a
    /// device that exports timelines. Read from the host-owned buffer, so,
    /// like [`Self::host_inner`], it panics if called from cdylib code.
    pub(crate) fn completion_timeline(&self) -> Option<&Arc<SurfaceCompletionTimeline>> {
        self.host_inner().completion_timeline()
    }

    /// Whether this is a tensor storage buffer another process may import: one
    /// made to be bound as neither vertices nor indices, whose memory may
    /// cross a process.
    pub(crate) fn is_a_tensor_another_process_may_import(&self) -> bool {
        !self.is_bound_as_geometry() && self.may_cross_a_process()
    }

    /// Whether this buffer was made to be bound as vertices, indices or both:
    /// a geometry buffer.
    pub(crate) fn is_bound_as_geometry(&self) -> bool {
        let usages = self.usages();
        usages.contains(BufferUsages::VERTEX) || usages.contains(BufferUsages::INDEX)
    }

    /// This buffer as a weak reference, which keeps none of its memory alive
    /// and names this buffer and no other while any reference does.
    pub(crate) fn weak_reference(&self) -> Weak<crate::vulkan::rhi::HostVulkanBuffer> {
        Arc::downgrade(&self.host_inner_arc())
    }

    /// Whether `weak` is a weak reference to this buffer.
    pub(crate) fn is_named_by(&self, weak: &Weak<crate::vulkan::rhi::HostVulkanBuffer>) -> bool {
        std::ptr::eq(weak.as_ptr(), self.host_inner())
    }

    /// Total buffer size in bytes. Cached at construction; pure POD
    /// read.
    pub fn byte_size(&self) -> u64 {
        self.byte_size_cached
    }

    /// Persistently mapped CPU pointer for HOST_VISIBLE allocations.
    /// Cached at construction; pure POD read. Returns null for DEVICE_LOCAL
    /// allocations, geometry buffers and DMA-BUF imports without HOST_VISIBLE
    /// among them.
    pub fn mapped_ptr(&self) -> *mut u8 {
        self.mapped_ptr_cached
    }

    /// Copy `bytes` into the start of this buffer's mapping, or say why they
    /// could not be.
    pub fn write_from(&self, bytes: &[u8]) -> Result<()> {
        self.write_at(0, bytes)
    }

    /// Copy `bytes` into this buffer's mapping from byte `offset` on, or say
    /// why they could not be.
    ///
    /// The one safe door onto the mapping, so the null check, the length check
    /// and the safety argument live on the type that owns it rather than in
    /// each caller.
    pub fn write_at(&self, offset: u64, bytes: &[u8]) -> Result<()> {
        let mapped = self.mapped_range(offset, bytes.len() as u64)?;
        // SAFETY: `mapped_range` proved the mapping holds `bytes.len()` bytes
        // from `mapped`, and `bytes` is a separate allocation the caller owns.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), mapped, bytes.len()) };
        Ok(())
    }

    /// Set every byte of this buffer to zero with GPU commands, and wait for
    /// them to finish; reaches a buffer no host mapping does.
    pub fn zero_every_byte_on_the_gpu(&self) -> Result<()> {
        self.host_inner().zero_every_byte_on_the_gpu()
    }

    /// Copy `byte_count` bytes of `source` from `source_offset` into this
    /// buffer from `destination_offset` with a GPU copy, and wait for it to
    /// finish. `source` must be a buffer of this device created for copying
    /// from.
    pub fn copy_in_from_buffer_on_the_gpu(
        &self,
        destination_offset: u64,
        source: &(impl crate::vulkan::rhi::VulkanBufferLike + ?Sized),
        source_offset: u64,
        byte_count: u64,
    ) -> Result<()> {
        self.host_inner().copy_in_from_buffer_on_the_gpu(
            destination_offset,
            source,
            source_offset,
            byte_count,
        )
    }

    /// Copy `bytes` into this buffer from `destination_offset` through
    /// transient staging and a GPU copy, and wait for it to finish.
    pub fn copy_in_from_host_bytes_on_the_gpu(
        &self,
        destination_offset: u64,
        bytes: &[u8],
    ) -> Result<()> {
        self.host_inner()
            .copy_in_from_host_bytes_on_the_gpu(destination_offset, bytes)
    }

    /// Where the mapping holds `length` bytes from byte `offset` on, refused
    /// when it does not or the buffer is not host-mapped.
    pub(crate) fn mapped_range(&self, offset: u64, length: u64) -> Result<*mut u8> {
        if offset
            .checked_add(length)
            .is_none_or(|end| end > self.byte_size())
        {
            return Err(Error::GpuError(format!(
                "this buffer holds {} bytes and {length} were offered from byte {offset}",
                self.byte_size(),
            )));
        }
        let mapped = self.mapped_ptr();
        if mapped.is_null() {
            return Err(Error::GpuError(
                "this buffer is not host-mapped, so nothing can be written into it".into(),
            ));
        }
        // SAFETY: `offset` is at most `byte_size()`, checked above, so the
        // result stays inside the mapping or one past its end.
        Ok(unsafe { mapped.add(offset as usize) })
    }

    /// Number of handles sharing this buffer's host `Arc`. Engine-internal — a
    /// lease-aware pool reads it to tell whether a holder in this process still
    /// has the slot.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn strong_count(&self) -> usize {
        // SAFETY: `handle` is `Arc::into_raw(Arc<HostVulkanBuffer>)` (see
        // `from_arc_into_raw`), its count held until Drop.
        unsafe {
            super::leaked_arc_strong_count::strong_count_of_leaked_arc::<
                crate::vulkan::rhi::HostVulkanBuffer,
            >(self.handle)
        }
    }

    /// Engine-internal clone of the underlying `Arc<HostVulkanBuffer>`
    /// (bumps the strong count by one). Used by host-side FullAccess
    /// bodies that must hand the same allocation to another RHI wrapper
    /// — e.g. `wrap_storage_buffer_as_pixel_buffer` re-wraps this
    /// buffer's `Arc` as a [`super::PixelBuffer`]. Balances against the
    /// returned `Arc`'s own `Drop`.
    ///
    /// **Panics if called from cdylib code** for the same reason
    /// [`Self::host_inner`] does — the handle is only dereferenceable in
    /// host-compiled code.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn host_inner_arc(&self) -> Arc<crate::vulkan::rhi::HostVulkanBuffer> {
        // SAFETY: `self.handle` is `Arc::into_raw(Arc<HostVulkanBuffer>)`
        // (see `from_arc_into_raw`). Incrementing the strong count and
        // reconstructing the `Arc` yields an owned clone whose `Drop`
        // balances this increment; the original handle stays valid.
        unsafe {
            let ptr = self.handle as *const crate::vulkan::rhi::HostVulkanBuffer;
            Arc::increment_strong_count(ptr);
            Arc::from_raw(ptr)
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl Clone for Buffer {
    fn clone(&self) -> Self {
        if !self.handle.is_null() {
            // SAFETY: `handle` is `Arc::into_raw(Arc<crate::vulkan::rhi::HostVulkanBuffer>)`
            // (see `from_arc_into_raw`); balanced by the Drop impl below.
            unsafe {
                Arc::increment_strong_count(
                    self.handle as *const crate::vulkan::rhi::HostVulkanBuffer,
                );
            }
        }
        Self {
            handle: self.handle,
            byte_size_cached: self.byte_size_cached,
            mapped_ptr_cached: self.mapped_ptr_cached,
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl Drop for Buffer {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // SAFETY: matched with the `Arc::into_raw` in
            // `from_arc_into_raw` and any `Clone` increment.
            unsafe {
                Arc::decrement_strong_count(
                    self.handle as *const crate::vulkan::rhi::HostVulkanBuffer,
                );
            }
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl std::fmt::Debug for Buffer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Buffer")
            .field("byte_size", &self.byte_size_cached)
            .finish()
    }
}

#[cfg(all(test, target_pointer_width = "64", target_os = "linux"))]
mod layout_tests {
    use super::*;

    #[test]
    fn buffer_is_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<Buffer>();
    }
}
