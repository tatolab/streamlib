// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::os::fd::{BorrowedFd, IntoRawFd as _, OwnedFd, RawFd};
use std::sync::Arc;

use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use streamlib::sdk::rhi::{PixelFormat, PixelPlanesWithinOneAllocation, TextureFormat};

use crate::python_attached_from_any_thread::{
    attached_from_any_thread, detached_from_any_thread, words_of_an_error_from_any_thread,
};
use crate::python_helper_process_pixel_exchange::{
    HelperCheckedOutPixelSurface, HelperCheckedOutSurface, HelperProcessGpuExchangeClient,
};

/// The unregistration a foreign-fd adoption owes the surface-share service:
/// one `release` op under the child-scoped registration id, closing the
/// service's dups and removing the entry the graph resolved.
pub(crate) struct HelperForeignSurfaceUnregisterDebt {
    exchange_client: Arc<HelperProcessGpuExchangeClient>,
    surface_id: String,
}

impl Drop for HelperForeignSurfaceUnregisterDebt {
    /// Best-effort: a service that is already gone released everything with
    /// its socket, and the crash watchdog covers a child that never gets
    /// here — so a failure is logged, never raised.
    ///
    /// Once the interpreter is gone the parent is told nothing, its channel
    /// having gone with it, and the service is still told.
    fn drop(&mut self) {
        attached_from_any_thread(|python| {
            if let Err(release_failure) = self
                .exchange_client
                .release_the_color_conversion_source_the_parent_resolved(python, &self.surface_id)
            {
                tracing::warn!(
                    "handing the parent the release of adopted surface {}'s conversion source \
                     failed ({release_failure}); the parent holds its import until this node \
                     stops",
                    self.surface_id
                );
            }
        });
        let released = detached_from_any_thread(|| {
            self.exchange_client
                .unregister_foreign_surface(&self.surface_id)
        });
        if let Err(release_failure) = released {
            tracing::warn!(
                "unregistering adopted surface {} failed ({}); the service's dup of the foreign \
                 fd stays open until this node stops",
                self.surface_id,
                words_of_an_error_from_any_thread(&release_failure)
            );
        }
    }
}

/// `DRM_FORMAT_MOD_LINEAR`: rows laid out one after another at the stated
/// pitch, the only modifier a buffer read through a plane layout can carry.
pub(crate) const DRM_FORMAT_MOD_LINEAR: u64 = 0;

/// Dup every plane fd for a Vulkan import, leaving the originals with the
/// surface so later exports answer locally. vkAllocateMemory takes fd
/// ownership only on success, so importing the originals would leave their
/// ownership ambiguous on a partial multi-plane failure.
///
/// Returned raw: ownership hands to the very next Vulkan import call. The
/// dups are collected as `OwnedFd` first so a partial duplication failure
/// closes the successes by scope.
pub(super) fn duplicate_plane_fds_for_import(plane_fds: &[OwnedFd]) -> PyResult<Vec<RawFd>> {
    let duplicated: Vec<OwnedFd> = plane_fds
        .iter()
        .map(|plane_fd| {
            plane_fd.try_clone().map_err(|duplicate_failure| {
                PyRuntimeError::new_err(format!(
                    "could not duplicate a plane fd for import: {duplicate_failure}"
                ))
            })
        })
        .collect::<PyResult<_>>()?;
    Ok(duplicated.into_iter().map(OwnedFd::into_raw_fd).collect())
}

/// Close a dup Vulkan refused ownership of — and this path can run per
/// frame. Single-plane only: a multi-plane failure leaves the tail's
/// ownership ambiguous (already-imported planes were freed by the callee's
/// teardown), and those dups leak, bounded by plane count.
pub(super) fn close_single_plane_dup_vulkan_refused(dup_raw_fds: &[RawFd]) {
    if let [only_plane_fd] = dup_raw_fds {
        // SAFETY: an fd Vulkan refused ownership of; ours alone.
        unsafe { libc::close(*only_plane_fd) };
    }
}

/// The allocation size and plane layout an `import_dma_buf` call describes.
///
/// A stated layout needs the allocation's byte size beside it. Without one, a
/// single plane's pitch is the byte size spread over whole rows, and several
/// planes sit tightly packed.
pub(crate) fn foreign_dma_buf_plane_layout(
    pixel_format: PixelFormat,
    width: u32,
    height: u32,
    byte_size: Option<u64>,
    plane_offsets: Option<Vec<u64>>,
    plane_strides: Option<Vec<u64>>,
    drm_format_modifier: u64,
) -> Result<(u64, PixelPlanesWithinOneAllocation), String> {
    if drm_format_modifier != DRM_FORMAT_MOD_LINEAR {
        return Err(format!(
            "import_dma_buf reads linear buffers only; drm_format_modifier \
             {drm_format_modifier:#x} is a tiled or compressed layout"
        ));
    }
    if width == 0 || height == 0 {
        return Err(
            "import_dma_buf needs a non-zero width and height; the fd carries no \
                    geometry of its own"
                .to_string(),
        );
    }
    let layout_refused = |refusal: streamlib::sdk::error::Error| refusal.to_string();
    let (allocation_byte_size, plane_offsets, plane_strides) = match (plane_offsets, plane_strides)
    {
        (Some(plane_offsets), Some(plane_strides)) => {
            let allocation_byte_size = byte_size.ok_or_else(|| {
                "import_dma_buf with plane_offsets and plane_strides needs byte_size, the size \
                 of the allocation the planes sit in"
                    .to_string()
            })?;
            (allocation_byte_size, plane_offsets, plane_strides)
        }
        (None, None) if pixel_format.plane_count() == 1 => {
            let allocation_byte_size = match byte_size {
                Some(allocation_byte_size) => allocation_byte_size,
                None => PixelPlanesWithinOneAllocation::tightly_packed_byte_size(
                    pixel_format,
                    width,
                    height,
                )
                .map_err(layout_refused)?,
            };
            if allocation_byte_size == 0 || !allocation_byte_size.is_multiple_of(u64::from(height))
            {
                return Err(format!(
                    "import_dma_buf byte_size {allocation_byte_size} is not a whole number of \
                     {height} rows; state plane_strides when the last row is unpadded"
                ));
            }
            (
                allocation_byte_size,
                vec![0],
                vec![allocation_byte_size / u64::from(height)],
            )
        }
        (None, None) => {
            let tight = PixelPlanesWithinOneAllocation::tightly_packed(pixel_format, width, height)
                .map_err(layout_refused)?;
            let allocation_byte_size = match byte_size {
                Some(allocation_byte_size) => allocation_byte_size,
                None => PixelPlanesWithinOneAllocation::tightly_packed_byte_size(
                    pixel_format,
                    width,
                    height,
                )
                .map_err(layout_refused)?,
            };
            (
                allocation_byte_size,
                tight.plane_offsets_bytes().to_vec(),
                tight.plane_strides_bytes().to_vec(),
            )
        }
        _ => {
            return Err(
                "import_dma_buf takes plane_offsets and plane_strides together or neither"
                    .to_string(),
            );
        }
    };
    let planes = PixelPlanesWithinOneAllocation::new(
        pixel_format,
        width,
        height,
        allocation_byte_size,
        plane_offsets,
        plane_strides,
        true,
    )
    .map_err(layout_refused)?;
    Ok((allocation_byte_size, planes))
}

/// `VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_SAMPLED_BIT`: a foreign
/// image laid out by a tiled modifier is only ever read, and a BGRA image
/// with a vendor's tiling need not support more.
const FOREIGN_TILED_DMA_BUF_TEXTURE_VK_IMAGE_USAGE: u32 = 0x01 | 0x04;

/// A foreign DMA-BUF holding one RGBA or BGRA image laid out by a tiled DRM
/// format modifier, as it registers: a texture the parent imports through the
/// modifier and samples, never a pixel buffer read row by row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ForeignDmaBufTextureWithATiledModifier {
    pub(crate) texture_format: TextureFormat,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) allocation_byte_size: u64,
    pub(crate) plane_offset_bytes: u64,
    pub(crate) plane_stride_bytes: u64,
    pub(crate) drm_format_modifier: u64,
}

impl ForeignDmaBufTextureWithATiledModifier {
    /// The texture an `import_dma_buf` call with a tiled `drm_format_modifier`
    /// describes, refused unless it is one plane of `rgba32` or `bgra32`
    /// inside a non-empty allocation.
    pub(crate) fn described_by(
        pixel_format: PixelFormat,
        width: u32,
        height: u32,
        allocation_byte_size: u64,
        plane_offsets_bytes: &[u64],
        plane_strides_bytes: &[u64],
        drm_format_modifier: u64,
    ) -> Result<Self, String> {
        if drm_format_modifier == DRM_FORMAT_MOD_LINEAR {
            return Err(
                "a linear DMA-BUF is read through its plane layout, not as a tiled texture"
                    .to_string(),
            );
        }
        let texture_format = match pixel_format {
            PixelFormat::Rgba32 => TextureFormat::Rgba8Unorm,
            PixelFormat::Bgra32 => TextureFormat::Bgra8Unorm,
            other => {
                return Err(format!(
                    "import_dma_buf takes a tiled drm_format_modifier                      {drm_format_modifier:#x} for rgba32 or bgra32, not {}",
                    other.wire_name()
                ));
            }
        };
        if width == 0 || height == 0 {
            return Err(
                "import_dma_buf needs a non-zero width and height; the fd carries no \
                 geometry of its own"
                    .to_string(),
            );
        }
        let ([plane_offset_bytes], [plane_stride_bytes]) =
            (plane_offsets_bytes, plane_strides_bytes)
        else {
            return Err(format!(
                "a {} image laid out by drm_format_modifier {drm_format_modifier:#x} is one \
                 plane, and the import states {} offsets and {} strides",
                pixel_format.wire_name(),
                plane_offsets_bytes.len(),
                plane_strides_bytes.len()
            ));
        };
        if allocation_byte_size == 0 || *plane_offset_bytes >= allocation_byte_size {
            return Err(format!(
                "a tiled image's plane at byte {plane_offset_bytes} lies outside its \
                 {allocation_byte_size}-byte allocation"
            ));
        }
        Ok(Self {
            texture_format,
            width,
            height,
            allocation_byte_size,
            plane_offset_bytes: *plane_offset_bytes,
            plane_stride_bytes: *plane_stride_bytes,
            drm_format_modifier,
        })
    }
}

impl HelperProcessGpuExchangeClient {
    /// Adopt a foreign DMA-BUF fd as a surface this graph can resolve.
    ///
    /// The fd crosses to the surface-share service over SCM_RIGHTS on a
    /// `check_in` (the kernel and the service each dup it — the caller keeps
    /// ownership of the original), with the plane layout of the pixels inside
    /// it and the mark that a foreign device writes it; the service mints a
    /// surface id, and the checkout of that id lands this process's own
    /// mapping of the memory. The returned surface carries the unregister
    /// debt: dropping the last share removes the service entry the adoption
    /// created.
    #[expect(
        clippy::too_many_arguments,
        reason = "each is one stated property of the foreign allocation"
    )]
    pub(crate) fn import_foreign_dma_buf(
        self: &Arc<Self>,
        python: Python<'_>,
        foreign_dma_buf_fd: RawFd,
        width: u32,
        height: u32,
        pixel_format: PixelFormat,
        allocation_byte_size: u64,
        planes: &PixelPlanesWithinOneAllocation,
    ) -> PyResult<HelperCheckedOutPixelSurface> {
        let checked_out = python.detach(|| {
            let adopted_surface_id = self.register_foreign_dma_buf(
                foreign_dma_buf_fd,
                width,
                height,
                pixel_format,
                allocation_byte_size,
                planes,
            )?;
            self.record_a_foreign_adoption(&adopted_surface_id);
            // The debt exists from the moment the service registered: if the
            // checkout below fails, this drops on the error path and removes
            // the entry instead of stranding the service's fd dup.
            let unregister_debt = HelperForeignSurfaceUnregisterDebt {
                exchange_client: Arc::clone(self),
                surface_id: adopted_surface_id.clone(),
            };
            let checked_out = self.check_out_and_import(&adopted_surface_id)?;
            let HelperCheckedOutSurface::PixelBuffer(mut checked_out_pixel_surface) = checked_out
            else {
                return Err(PyRuntimeError::new_err(format!(
                    "adopted surface {adopted_surface_id:?} resolved to a texture \
                     registration; check_in registers pixel buffers only"
                )));
            };
            checked_out_pixel_surface.unregister_foreign_from_surface_share = Some(unregister_debt);
            Ok(checked_out_pixel_surface)
        })?;
        Ok(checked_out)
    }

    /// Register a foreign DMA-BUF fd with the surface-share service, with the
    /// plane layout of the pixels inside it and the mark that a foreign device
    /// writes it, and return the surface id the service minted. The caller
    /// owes the registration its [`Self::unregister_foreign_surface`].
    pub(crate) fn register_foreign_dma_buf(
        &self,
        foreign_dma_buf_fd: RawFd,
        width: u32,
        height: u32,
        pixel_format: PixelFormat,
        allocation_byte_size: u64,
        planes: &PixelPlanesWithinOneAllocation,
    ) -> PyResult<String> {
        let mut check_in_request = serde_json::json!({
            "op": "check_in",
            "runtime_id": self.foreign_surface_registration_runtime_id,
            "width": width,
            "height": height,
            "format": pixel_format.wire_name(),
            "resource_type": "pixel_buffer",
            "handle_type": "dma_buf",
            "plane_sizes": [allocation_byte_size],
            "plane_offsets": [0u64],
            "plane_strides": [planes.plane_strides_bytes()[0]],
        });
        planes.write_surface_share_fields(&mut check_in_request);
        self.check_in_a_foreign_dma_buf(&check_in_request, foreign_dma_buf_fd)
    }
}

impl HelperProcessGpuExchangeClient {
    /// Register a foreign DMA-BUF fd holding `texture` with the surface-share
    /// service as a texture the parent imports through its DRM format
    /// modifier, and return the surface id the service minted. The caller
    /// owes the registration its [`Self::unregister_foreign_surface`].
    pub(crate) fn register_foreign_dma_buf_texture_with_a_tiled_modifier(
        &self,
        foreign_dma_buf_fd: RawFd,
        texture: &ForeignDmaBufTextureWithATiledModifier,
    ) -> PyResult<String> {
        let check_in_request = serde_json::json!({
            "op": "check_in",
            "runtime_id": self.foreign_surface_registration_runtime_id,
            "width": texture.width,
            "height": texture.height,
            "format": texture.texture_format.wire_name(),
            "resource_type": "texture",
            "handle_type": "dma_buf",
            "plane_sizes": [texture.allocation_byte_size],
            "plane_offsets": [texture.plane_offset_bytes],
            "plane_strides": [texture.plane_stride_bytes],
            "drm_format_modifier": texture.drm_format_modifier,
            "vk_image_usage": FOREIGN_TILED_DMA_BUF_TEXTURE_VK_IMAGE_USAGE,
            "vk_image_allocation_size": texture.allocation_byte_size,
        });
        self.check_in_a_foreign_dma_buf(&check_in_request, foreign_dma_buf_fd)
    }

    /// Send `check_in_request` with `foreign_dma_buf_fd` and return the
    /// surface id the service minted for it.
    fn check_in_a_foreign_dma_buf(
        &self,
        check_in_request: &serde_json::Value,
        foreign_dma_buf_fd: RawFd,
    ) -> PyResult<String> {
        if foreign_dma_buf_fd < 0 {
            return Err(PyRuntimeError::new_err(format!(
                "a foreign DMA-BUF's fd is not {foreign_dma_buf_fd}"
            )));
        }
        // SAFETY: the caller keeps its fd open through the adoption; one that
        // names nothing open is refused by the kernel as it is sent.
        let foreign_dma_buf = unsafe { BorrowedFd::borrow_raw(foreign_dma_buf_fd) };
        let (check_in_response, _no_fds_back) =
            self.surface_share_request_with_handles(check_in_request, &[foreign_dma_buf])?;
        if let Some(check_in_error) = check_in_response
            .get("error")
            .and_then(|value| value.as_str())
        {
            return Err(PyRuntimeError::new_err(format!(
                "the surface-share service refused to adopt the foreign DMA-BUF: \
                 {check_in_error}"
            )));
        }
        check_in_response
            .get("surface_id")
            .and_then(|value| value.as_str())
            .map(str::to_string)
            .ok_or_else(|| {
                PyRuntimeError::new_err(
                    "the surface-share service's check_in answered without a surface_id",
                )
            })
    }
}

/// The adoption round trip against a real surface-share service, at the
/// socket seam the Vulkan-free half of `import_dma_buf` rides.
///
/// Provable without a GPU — the fd genuinely crosses via SCM_RIGHTS and the
/// service dups it, so a sized memfd stands in for a DMA-BUF: registration
/// bookkeeping never touches the memory. The Vulkan mapping of an adopted
/// surface is `requires_gpu` and runs on the rig.
#[cfg(test)]
mod foreign_dma_buf_adoption_tests;
