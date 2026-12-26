// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The file descriptors a helper hands native code for a surface's memory: a
//! DMA-BUF, or an OPAQUE_FD with the shape its import must reproduce.

use std::os::fd::{IntoRawFd as _, OwnedFd, RawFd};

use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;

use streamlib_gpu_frame_import_client::SurfaceShareTransferredHandle;

use super::super::{HelperCheckedOutPixelSurface, HelperCheckedOutSurface};
use super::texture::HelperCheckedOutTextureSurface;
use crate::python_node_context::{ExportedVkImageCreationRecipe, OpaqueFdExportContract};

/// Dup one memory fd, refusing by `duplicated_owner` (`this surface's`)
/// when the kernel will not.
pub(super) fn duplicate_memory_fd(
    memory_fd: &SurfaceShareTransferredHandle,
    duplicated_owner: std::fmt::Arguments<'_>,
) -> PyResult<SurfaceShareTransferredHandle> {
    memory_fd.try_clone().map_err(|duplicate_failure| {
        PyRuntimeError::new_err(format!(
            "could not duplicate {duplicated_owner} memory fd: {duplicate_failure}"
        ))
    })
}

/// Which handle type a checked-out pixel buffer's memory crossed as.
pub(crate) enum HelperPixelBufferMemoryFlavor {
    /// DMA-BUF planes. The delivered fds are kept so `export_dma_buf`
    /// answers from them: they are the same fds a host-side export would
    /// mint — the check-out is a kernel dup of that export — so the child
    /// answers locally instead of asking for something it already holds.
    DmaBuf {
        exportable_plane_fds: Vec<SurfaceShareTransferredHandle>,
    },
    /// One OPAQUE_FD allocation — what a pooled frame is on a device without
    /// DMA-BUF export. A dup of the fd the Vulkan import took,
    /// which `export_opaque_fd` answers from, with the contract the
    /// registration stated.
    OpaqueFd {
        exportable_memory_fd: SurfaceShareTransferredHandle,
        export_contract: OpaqueFdExportContract,
    },
}

/// What a checked-out texture's raw-handle exports answer from.
pub(super) struct TextureRawHandleExportSource {
    pub(super) exportable_memory_fd: SurfaceShareTransferredHandle,
    /// The host allocation's byte size, which a native import must pass to its
    /// own allocator.
    pub(super) allocation_byte_size: u64,
    /// The `VkImageCreateInfo` the exporter used, so a foreign re-import
    /// reproduces its image byte for byte.
    pub(super) vk_image_creation_recipe: ExportedVkImageCreationRecipe,
    /// `Some` where the memory is an OPAQUE_FD allocation, `None` where it is a
    /// DMA-BUF.
    pub(super) opaque_fd_export_contract: Option<OpaqueFdExportContract>,
}

/// What `export_opaque_fd` hands across: the freshly dup'd memory fd —
/// caller-owned from this moment — plus the allocation-stable shape a
/// foreign Vulkan or CUDA external-memory import must reproduce.
pub(crate) struct OpaqueFdAllocationExportDescription {
    pub(crate) exported_memory_fd: OwnedFd,
    pub(crate) allocation_byte_size: u64,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) format_wire_name: &'static str,
    /// Present when the allocation backs a texture.
    pub(crate) vk_image_creation_recipe: Option<ExportedVkImageCreationRecipe>,
    pub(crate) dedicated_allocation: bool,
    pub(crate) export_contract: OpaqueFdExportContract,
}

/// Dup the first plane fd so the caller can hand it to native code without
/// disturbing the surface's own mapping.
fn duplicate_first_plane_fd_for_export(exported_plane_fds: &[OwnedFd]) -> PyResult<OwnedFd> {
    let first_plane_fd = exported_plane_fds.first().ok_or_else(|| {
        PyRuntimeError::new_err(
            "this surface was checked out with no plane fd to export; nothing to hand to native \
             code",
        )
    })?;
    duplicate_memory_fd(first_plane_fd, format_args!("this surface's"))
}

impl HelperCheckedOutPixelSurface {
    /// A DMA-BUF fd for the first plane, and the plane's byte size.
    ///
    /// The fd is a `dup` of the one this process was handed at check-out,
    /// so the caller owns it and closing it does not disturb this
    /// surface's own mapping. Refused by name for an OPAQUE_FD pixel
    /// buffer, pointing at `export_opaque_fd`, so this name never
    /// mislabels an fd.
    pub(crate) fn export_dma_buf(&self) -> PyResult<(RawFd, u64)> {
        let HelperPixelBufferMemoryFlavor::DmaBuf {
            exportable_plane_fds,
        } = &self.pixel_buffer_pool_slot_import.memory_flavor
        else {
            return Err(PyRuntimeError::new_err(format!(
                "surface {:?} is an OPAQUE_FD pixel buffer — what a pooled frame is on a \
                 device without DMA-BUF export — so it has no DMA-BUF fd to hand out; \
                 `export_opaque_fd` hands its memory fd out under its own name",
                self.surface_id
            )));
        };
        let exported = duplicate_first_plane_fd_for_export(exportable_plane_fds)?;
        Ok((
            exported.into_raw_fd(),
            self.pixel_buffer_pool_slot_import
                .consumer_buffer
                .plane_size(0),
        ))
    }

    /// The OPAQUE_FD memory fd plus the allocation-stable shape a foreign
    /// import must reproduce; a pixel buffer has no image recipe.
    ///
    /// The mirror of the refusal above: a DMA-BUF pixel buffer is refused
    /// by name, pointing at `export_dma_buf`.
    pub(crate) fn export_opaque_fd(&self) -> PyResult<OpaqueFdAllocationExportDescription> {
        let HelperPixelBufferMemoryFlavor::OpaqueFd {
            exportable_memory_fd,
            export_contract,
        } = &self.pixel_buffer_pool_slot_import.memory_flavor
        else {
            return Err(a_dma_buf_pixel_buffer_exports_no_opaque_fd_error(
                &self.surface_id,
            ));
        };
        Ok(OpaqueFdAllocationExportDescription {
            exported_memory_fd: duplicate_memory_fd(
                exportable_memory_fd,
                format_args!("surface {:?}'s", self.surface_id),
            )?,
            // What this process's own import stated: the size an OPAQUE_FD
            // import must match, which the pool slot's driver requirement
            // can pad past the frame's bytes.
            allocation_byte_size: self
                .pixel_buffer_pool_slot_import
                .consumer_buffer
                .imported_allocation_byte_size(),
            width: self.width,
            height: self.height,
            format_wire_name: self.format.wire_name(),
            vk_image_creation_recipe: None,
            // DEDICATED_MEMORY by construction for the flavor
            // (`HostVulkanBuffer::new_exported_as_an_opaque_handle`).
            dedicated_allocation: true,
            export_contract: *export_contract,
        })
    }
}

/// The refusal `export_opaque_fd` gives a DMA-BUF pixel buffer, pointing at
/// the door its flavor does have.
pub(super) fn a_dma_buf_pixel_buffer_exports_no_opaque_fd_error(surface_id: &str) -> PyErr {
    PyRuntimeError::new_err(format!(
        "surface {surface_id:?} is a DMA-BUF pixel buffer: `export_dma_buf` hands its memory \
         fd out under that name. Only an OPAQUE_FD allocation exports under this one"
    ))
}

impl HelperCheckedOutSurface {
    /// A DMA-BUF fd for the surface's first plane plus its byte size,
    /// whichever backing answers.
    pub(crate) fn export_dma_buf(&self) -> PyResult<(RawFd, u64)> {
        match self {
            Self::PixelBuffer(pixel_surface) => pixel_surface.export_dma_buf(),
            Self::Texture(texture_surface) => texture_surface.export_dma_buf(),
            Self::AcquiredDeviceTexture(_) => {
                Err(an_acquired_device_texture_carries_no_exportable_fd_error())
            }
            Self::StorageBuffer(_) => Err(super::super::a_tensor_surface_is_not_a_pixel_surface()),
        }
    }

    /// The OPAQUE_FD memory fd plus its allocation-stable shape, or the
    /// refusal naming the right door.
    pub(crate) fn export_opaque_fd(&self) -> PyResult<OpaqueFdAllocationExportDescription> {
        match self {
            Self::PixelBuffer(pixel_surface) => pixel_surface.export_opaque_fd(),
            Self::Texture(texture_surface) => texture_surface.export_opaque_fd(),
            Self::AcquiredDeviceTexture(_) => {
                Err(an_acquired_device_texture_carries_no_exportable_fd_error())
            }
            Self::StorageBuffer(_) => Err(super::super::a_tensor_surface_is_not_a_pixel_surface()),
        }
    }
}

/// The refusal both export spellings share for a device texture acquired
/// by name: no memory was checked out into this process, so there is no
/// fd to hand out.
fn an_acquired_device_texture_carries_no_exportable_fd_error() -> PyErr {
    PyRuntimeError::new_err(
        "this surface is a device texture acquired by name: no memory was checked out \
         into this process, so there is no fd to export. Resolve its surface id to \
         check the texture handle out",
    )
}

impl HelperCheckedOutTextureSurface {
    /// A DMA-BUF fd for the texture's first plane and the allocation's
    /// byte size — the handle itself, not a linear view of it.
    ///
    /// Refused by name for an OPAQUE_FD-flavored texture, pointing at
    /// `export_opaque_fd`: that fd is not a DMA-BUF, and handing it out
    /// under this name would fail at the receiver's EGL or V4L2 import
    /// with a driver error instead of here.
    pub(crate) fn export_dma_buf(&self) -> PyResult<(RawFd, u64)> {
        let export_source = &self.texture_pool_slot_import.raw_handle_export_source;
        if export_source.opaque_fd_export_contract.is_some() {
            return Err(PyRuntimeError::new_err(
                "this texture's memory is OPAQUE_FD-flavored: it imports through Vulkan or \
                 CUDA external memory, not as a DMA-BUF, and `export_opaque_fd` hands its \
                 handle out under its own name. Only an explicit-DRM-modifier DMA-BUF \
                 texture exports under this one",
            ));
        }
        let exported = duplicate_memory_fd(
            &export_source.exportable_memory_fd,
            format_args!("this texture's"),
        )?;
        Ok((exported.into_raw_fd(), export_source.allocation_byte_size))
    }

    /// The OPAQUE_FD memory fd plus the allocation-stable shape a foreign
    /// Vulkan or CUDA external-memory import must reproduce.
    ///
    /// The mirror of the refusal above: a DMA-BUF-flavored texture is
    /// refused by name, pointing at `export_dma_buf`.
    pub(crate) fn export_opaque_fd(&self) -> PyResult<OpaqueFdAllocationExportDescription> {
        let export_source = &self.texture_pool_slot_import.raw_handle_export_source;
        let Some(export_contract) = export_source.opaque_fd_export_contract else {
            return Err(PyRuntimeError::new_err(
                "this texture's memory is DMA-BUF-flavored: `export_dma_buf` hands its fd \
                 out under that name. Only an OPAQUE_FD texture — the flavor storage-usage \
                 kernel outputs take — exports under this one",
            ));
        };
        let exported_memory_fd = duplicate_memory_fd(
            &export_source.exportable_memory_fd,
            format_args!("this texture's"),
        )?;
        Ok(OpaqueFdAllocationExportDescription {
            exported_memory_fd,
            allocation_byte_size: export_source.allocation_byte_size,
            width: self.width,
            height: self.height,
            format_wire_name: self.format.wire_name(),
            vk_image_creation_recipe: Some(export_source.vk_image_creation_recipe),
            // DEDICATED_MEMORY by construction for the flavor
            // (`HostVulkanTexture::new_exported_as_an_opaque_handle`); a Vulkan importer
            // chains `VkMemoryDedicatedAllocateInfo`, a CUDA importer sets
            // `cudaExternalMemoryDedicated`.
            dedicated_allocation: true,
            export_contract,
        })
    }
}
