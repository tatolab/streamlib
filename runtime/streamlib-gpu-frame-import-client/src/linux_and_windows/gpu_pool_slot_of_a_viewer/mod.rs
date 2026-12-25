// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A pool slot as a viewer holds it, a pixel buffer or a texture: the memory's
//! handles and layout, handed on to whatever displays the frame.

#[cfg(target_os = "linux")]
use std::os::fd::{AsFd as _, BorrowedFd};
use std::sync::{Arc, OnceLock};

use streamlib_consumer_rhi::{ConsumerVulkanBuffer, ConsumerVulkanDevice, TextureFormat};
use streamlib_surface_client::{
    CheckedOutPixelBuffer, CheckedOutPixelBufferMemory, CheckedOutTexture, CheckedOutTextureMemory,
    SurfaceShareCheckOutHandles, resource_type_of_a_check_out,
};

use super::SurfaceShareTransferredHandle;

/// `DRM_FORMAT_MOD_LINEAR`: a pixel buffer's DMA-BUF planes are linear rows.
#[cfg(target_os = "linux")]
const DRM_FORMAT_MOD_LINEAR: u64 = 0;

/// One pool slot's memory, as the surface-sharing service handed it to a
/// viewer: shared by every frame over the slot.
pub struct GpuPoolSlotOfAViewer {
    memory_of_the_slot: MemoryOfAGpuPoolSlotOfAViewer,
    /// The CPU's view of an opaque-handle pixel buffer, imported on its first read.
    cpu_readable_import: OnceLock<ConsumerVulkanBuffer>,
}

enum MemoryOfAGpuPoolSlotOfAViewer {
    PixelBuffer(CheckedOutPixelBuffer),
    Texture(CheckedOutTexture),
}

/// One DMA-BUF plane of a viewed pool slot, as a display imports it.
#[cfg(target_os = "linux")]
pub struct DmaBufPlaneOfAGpuPoolSlotOfAViewer<'pool_slot> {
    /// The plane's DMA-BUF; a texture's planes share its one memory fd.
    pub fd: BorrowedFd<'pool_slot>,
    /// The plane's byte offset into its DMA-BUF.
    pub offset: u64,
    /// The plane's row pitch, padding included.
    pub stride: u64,
    /// The plane's byte size from its offset.
    pub size: u64,
}

impl GpuPoolSlotOfAViewer {
    /// Read the service's answer to an `import_pool_slot` of `pool_slot_key`
    /// and the descriptors it carried.
    pub(crate) fn from_the_import_reply(
        pool_slot_key: &str,
        reply: &serde_json::Value,
        received_handles: Vec<SurfaceShareTransferredHandle>,
    ) -> Result<Self, String> {
        let SurfaceShareCheckOutHandles { plane_handles, .. } =
            SurfaceShareCheckOutHandles::split_off_the_timeline_handles(reply, received_handles)
                .map_err(|refusal| format!("import_pool_slot of {pool_slot_key:?}: {refusal}"))?;
        let memory_of_the_slot = match resource_type_of_a_check_out(reply) {
            "pixel_buffer" => MemoryOfAGpuPoolSlotOfAViewer::PixelBuffer(
                CheckedOutPixelBuffer::from_check_out(pool_slot_key, reply, plane_handles)?,
            ),
            "texture" => {
                let texture =
                    CheckedOutTexture::from_check_out(pool_slot_key, reply, plane_handles)?;
                #[cfg(target_os = "linux")]
                refuse_a_texture_no_display_could_import(pool_slot_key, &texture)?;
                MemoryOfAGpuPoolSlotOfAViewer::Texture(texture)
            }
            other => {
                return Err(format!(
                    "pool slot {pool_slot_key:?} is registered as a {other:?}; a viewer imports \
                     pixel buffers and textures only"
                ));
            }
        };
        Ok(Self {
            memory_of_the_slot,
            cpu_readable_import: OnceLock::new(),
        })
    }

    /// The slot's width in pixels.
    pub fn width(&self) -> u32 {
        match &self.memory_of_the_slot {
            MemoryOfAGpuPoolSlotOfAViewer::PixelBuffer(pixel_buffer) => pixel_buffer.width,
            MemoryOfAGpuPoolSlotOfAViewer::Texture(texture) => texture.width,
        }
    }

    /// The slot's height in pixels.
    pub fn height(&self) -> u32 {
        match &self.memory_of_the_slot {
            MemoryOfAGpuPoolSlotOfAViewer::PixelBuffer(pixel_buffer) => pixel_buffer.height,
            MemoryOfAGpuPoolSlotOfAViewer::Texture(texture) => texture.height,
        }
    }

    /// The wire name of the slot's format: a pixel buffer's (`"rgba32"`,
    /// `"bgra32"`, …) or a texture's (`"rgba8_unorm"`, …).
    pub fn format_wire_name(&self) -> &str {
        match &self.memory_of_the_slot {
            MemoryOfAGpuPoolSlotOfAViewer::PixelBuffer(pixel_buffer) => {
                &pixel_buffer.format_wire_name
            }
            MemoryOfAGpuPoolSlotOfAViewer::Texture(texture) => &texture.format_wire_name,
        }
    }

    /// The first plane's row pitch, padding included: a texture's stated
    /// DMA-BUF row pitch, or its tightly packed rows when it crossed as
    /// an opaque handle or a Direct3D 11 texture, whose tiling has no row
    /// pitch of its own.
    pub fn bytes_per_row(&self) -> u64 {
        match &self.memory_of_the_slot {
            MemoryOfAGpuPoolSlotOfAViewer::PixelBuffer(pixel_buffer) => pixel_buffer.bytes_per_row,
            MemoryOfAGpuPoolSlotOfAViewer::Texture(texture) => match &texture.memory {
                #[cfg(target_os = "linux")]
                CheckedOutTextureMemory::DmaBuf { plane_strides, .. } => {
                    plane_strides.first().copied().unwrap_or(0)
                }
                #[cfg(target_os = "windows")]
                CheckedOutTextureMemory::D3d11Texture { .. } => {
                    tightly_packed_bytes_per_row_of(texture)
                }
                CheckedOutTextureMemory::OpaqueHandle { .. } => {
                    tightly_packed_bytes_per_row_of(texture)
                }
            },
        }
    }

    /// The DRM format modifier of the slot's DMA-BUF planes, which a display
    /// imports them with: linear for a pixel buffer, the producer's for a
    /// texture; `None` when the memory crossed as an opaque handle.
    #[cfg(target_os = "linux")]
    pub fn dma_buf_drm_format_modifier(&self) -> Option<u64> {
        match &self.memory_of_the_slot {
            MemoryOfAGpuPoolSlotOfAViewer::PixelBuffer(CheckedOutPixelBuffer {
                memory: CheckedOutPixelBufferMemory::DmaBuf { .. },
                ..
            }) => Some(DRM_FORMAT_MOD_LINEAR),
            MemoryOfAGpuPoolSlotOfAViewer::Texture(CheckedOutTexture {
                memory:
                    CheckedOutTextureMemory::DmaBuf {
                        drm_format_modifier,
                        ..
                    },
                ..
            }) => Some(*drm_format_modifier),
            _ => None,
        }
    }

    /// Each DMA-BUF plane of the slot, first plane first, for a display that
    /// imports them itself; `None` when the memory crossed as an opaque handle,
    /// which only [`Self::bytes_for_a_cpu_read`] reads.
    #[cfg(target_os = "linux")]
    pub fn dma_buf_planes(&self) -> Option<Vec<DmaBufPlaneOfAGpuPoolSlotOfAViewer<'_>>> {
        match &self.memory_of_the_slot {
            MemoryOfAGpuPoolSlotOfAViewer::PixelBuffer(CheckedOutPixelBuffer {
                memory: CheckedOutPixelBufferMemory::DmaBuf { plane_fds },
                plane_sizes,
                bytes_per_row,
                ..
            }) => Some(
                plane_fds
                    .iter()
                    .zip(plane_sizes)
                    .map(
                        |(plane_fd, plane_size)| DmaBufPlaneOfAGpuPoolSlotOfAViewer {
                            fd: plane_fd.as_fd(),
                            offset: 0,
                            stride: *bytes_per_row,
                            size: *plane_size,
                        },
                    )
                    .collect(),
            ),
            MemoryOfAGpuPoolSlotOfAViewer::Texture(CheckedOutTexture {
                memory:
                    CheckedOutTextureMemory::DmaBuf {
                        memory_fd,
                        plane_offsets,
                        plane_strides,
                        ..
                    },
                allocation_byte_size,
                ..
            }) => Some(
                plane_offsets
                    .iter()
                    .zip(plane_strides)
                    .map(
                        |(plane_offset, plane_stride)| DmaBufPlaneOfAGpuPoolSlotOfAViewer {
                            fd: memory_fd.as_fd(),
                            offset: *plane_offset,
                            stride: *plane_stride,
                            size: allocation_byte_size.saturating_sub(*plane_offset),
                        },
                    )
                    .collect(),
            ),
            _ => None,
        }
    }

    /// The UUID of the device that exported memory which crossed as
    /// an opaque handle, which a CPU read imports on; `None` for memory a
    /// display imports.
    pub fn opaque_handle_exporting_device_uuid(&self) -> Option<[u8; 16]> {
        match &self.memory_of_the_slot {
            MemoryOfAGpuPoolSlotOfAViewer::PixelBuffer(CheckedOutPixelBuffer {
                memory:
                    CheckedOutPixelBufferMemory::OpaqueHandle {
                        exporting_device_uuid,
                        ..
                    },
                ..
            })
            | MemoryOfAGpuPoolSlotOfAViewer::Texture(CheckedOutTexture {
                memory:
                    CheckedOutTextureMemory::OpaqueHandle {
                        exporting_device_uuid,
                        ..
                    },
                ..
            }) => Some(*exporting_device_uuid),
            _ => None,
        }
    }

    /// The handle of the shared Direct3D 11 texture the slot is, and the UUID
    /// of the device whose graphics card holds it, which alone can open it;
    /// `None` when the memory crossed as an opaque handle.
    #[cfg(target_os = "windows")]
    pub fn d3d11_texture_and_its_device_uuid(
        &self,
    ) -> Option<(std::os::windows::io::BorrowedHandle<'_>, [u8; 16])> {
        use std::os::windows::io::AsHandle as _;
        match &self.memory_of_the_slot {
            MemoryOfAGpuPoolSlotOfAViewer::Texture(CheckedOutTexture {
                memory:
                    CheckedOutTextureMemory::D3d11Texture {
                        texture_handle,
                        exporting_device_uuid,
                    },
                ..
            }) => Some((texture_handle.as_handle(), *exporting_device_uuid)),
            _ => None,
        }
    }

    /// The slot's first plane as the CPU reads it, through an import made at
    /// the first read on `consumer_vulkan_device` — the device
    /// [`Self::opaque_handle_exporting_device_uuid`] names, which every later read
    /// reuses: the fallback for memory that crossed as an opaque handle, which a
    /// display cannot import.
    pub fn bytes_for_a_cpu_read(
        &self,
        consumer_vulkan_device: &Arc<ConsumerVulkanDevice>,
    ) -> Result<&[u8], String> {
        let (memory_handle, vk_memory_type_index, plane_sizes) = match &self.memory_of_the_slot {
            MemoryOfAGpuPoolSlotOfAViewer::PixelBuffer(CheckedOutPixelBuffer {
                memory:
                    CheckedOutPixelBufferMemory::OpaqueHandle {
                        memory_handle,
                        vk_memory_type_index,
                        ..
                    },
                plane_sizes,
                ..
            }) => (memory_handle, *vk_memory_type_index, plane_sizes),
            MemoryOfAGpuPoolSlotOfAViewer::Texture(CheckedOutTexture {
                memory: CheckedOutTextureMemory::OpaqueHandle { .. },
                width,
                height,
                format_wire_name,
                ..
            }) => {
                return Err(format!(
                    "the {width}x{height} {format_wire_name} texture crossed as an opaque handle in \
                     the GPU's own tiling, which neither a display imports nor the CPU reads \
                     as rows"
                ));
            }
            _ => {
                return Err(
                    "a pool slot a display imports is read by importing it there, not through a \
                     CPU import"
                        .into(),
                );
            }
        };
        let plane0_size = plane_sizes
            .first()
            .copied()
            .filter(|&plane0_size| plane0_size > 0)
            .ok_or("the pool slot's import stated no first plane size")?;
        if let Some(imported) = self.cpu_readable_import.get() {
            return mapped_bytes(imported, plane0_size);
        }
        let imported = imported_for_a_cpu_read(
            consumer_vulkan_device,
            memory_handle,
            plane0_size,
            vk_memory_type_index,
        )?;
        mapped_bytes(
            self.cpu_readable_import.get_or_init(|| imported),
            plane0_size,
        )
    }
}

/// Refuse a DMA-BUF texture that does not state one row pitch for each plane
/// offset, which a display imports it by.
#[cfg(target_os = "linux")]
fn refuse_a_texture_no_display_could_import(
    pool_slot_key: &str,
    texture: &CheckedOutTexture,
) -> Result<(), String> {
    if let CheckedOutTextureMemory::DmaBuf {
        plane_offsets,
        plane_strides,
        ..
    } = &texture.memory
        && (plane_offsets.is_empty() || plane_offsets.len() != plane_strides.len())
    {
        return Err(format!(
            "texture pool slot {pool_slot_key:?} is registered with {} plane offset(s) and {} \
             row pitch(es); a display imports a DMA-BUF texture by one of each per plane",
            plane_offsets.len(),
            plane_strides.len(),
        ));
    }
    Ok(())
}

fn imported_for_a_cpu_read(
    consumer_vulkan_device: &Arc<ConsumerVulkanDevice>,
    memory_handle: &SurfaceShareTransferredHandle,
    plane0_size: u64,
    vk_memory_type_index: u32,
) -> Result<ConsumerVulkanBuffer, String> {
    let duplicated_for_import = memory_handle.try_clone().map_err(|duplicate_failure| {
        format!("could not duplicate the pool slot's memory handle for import: {duplicate_failure}")
    })?;
    ConsumerVulkanBuffer::from_opaque_handle_at_stated_memory_type_index(
        consumer_vulkan_device,
        duplicated_for_import,
        plane0_size,
        vk_memory_type_index,
    )
    .map_err(|import_failure| {
        format!(
            "Vulkan could not import the pool slot's opaque-handle memory at memory type index \
             {vk_memory_type_index}: {import_failure}"
        )
    })
}

fn mapped_bytes(imported: &ConsumerVulkanBuffer, plane0_size: u64) -> Result<&[u8], String> {
    let mapped = imported.mapped_ptr();
    if mapped.is_null() {
        return Err("the pool slot's memory imported without a host mapping".into());
    }
    // SAFETY: the import maps `plane0_size` bytes for as long as it lives,
    // and it lives as long as the slot that holds it.
    Ok(unsafe { std::slice::from_raw_parts(mapped, plane0_size as usize) })
}

#[cfg(test)]
mod tests;

fn tightly_packed_bytes_per_row_of(texture: &CheckedOutTexture) -> u64 {
    TextureFormat::from_wire_name(&texture.format_wire_name)
        .map(|format| u64::from(format.bytes_per_pixel()))
        .unwrap_or(0)
        * u64::from(texture.width)
}
