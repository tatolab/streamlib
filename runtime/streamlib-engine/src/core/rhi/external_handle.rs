// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! RHI external handle for cross-process GPU resource sharing.

use crate::core::Result;

/// Platform-agnostic GPU resource handle for cross-process sharing.
///
/// This enum represents a handle that can be sent to another process,
/// which can then import the GPU resource without copying data.
#[derive(Debug)]
pub enum RhiExternalHandle {
    /// macOS: a send right naming an IOSurface, from
    /// `IOSurfaceCreateMachPort()`. Must travel as a Mach port descriptor;
    /// the surface itself is private, so no id resolves it elsewhere.
    #[cfg(target_os = "macos")]
    IOSurfaceMachPort { port: u32 },

    /// Linux: DMA-BUF file descriptor.
    /// Must be passed via SCM_RIGHTS ancillary data.
    #[cfg(target_os = "linux")]
    DmaBuf {
        fd: std::os::fd::OwnedFd,
        size: usize,
    },

    /// Linux and Windows: an opaque handle for Vulkan-aware importers.
    ///
    /// Used for cross-process Vulkan memory sharing where the importer is
    /// also Vulkan-aware (CUDA via UUID-matched device, OpenCL, another
    /// VkInstance) and tile-aware DRM-modifier negotiation isn't needed.
    /// Crosses as SCM_RIGHTS ancillary data on Linux, duplicated into the
    /// other process on Windows.
    ///
    /// Source-side allocation is via
    /// [`crate::vulkan::rhi::HostVulkanBuffer::new_exported_as_an_opaque_handle`].
    /// Import is at the exporter's memory type index, via
    /// [`crate::vulkan::rhi::HostVulkanBuffer::from_opaque_handle_at_stated_memory_type_index`]
    /// or `streamlib_consumer_rhi::ConsumerVulkanBuffer::from_opaque_handle_at_stated_memory_type_index`,
    /// or, in CUDA's case, `cudaImportExternalMemory` with
    /// `cudaExternalMemoryHandleTypeOpaqueFd` directly.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    OpaqueHandle {
        opaque_handle: streamlib_consumer_rhi::opaque_handle::OwnedOpaqueHandle,
        size: usize,
        /// `vmaGetAllocationInfo().memoryType` of the exporting allocation:
        /// an opaque handle has no properties query, so a conforming import
        /// must be told it.
        exporting_allocation_memory_type_index: u32,
    },
}

impl RhiExternalHandle {
    /// The plane size the exporter stated for this handle.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub fn stated_size(&self) -> usize {
        match self {
            #[cfg(target_os = "linux")]
            RhiExternalHandle::DmaBuf { size, .. } => *size,
            RhiExternalHandle::OpaqueHandle { size, .. } => *size,
        }
    }
}

/// Extension trait for exporting PixelBuffer to external handle.
pub trait RhiPixelBufferExport {
    /// Export the GPU buffer for sharing with another process.
    fn export_handle(&self) -> Result<RhiExternalHandle>;

    /// Export one handle per plane for multi-plane DMA-BUFs. The default
    /// implementation wraps [`Self::export_handle`] in a single-element vec
    /// — correct for every single-allocation format in tree today (BGRA,
    /// RGBA, NV12 contiguous). Backends that truly split planes across
    /// separate allocations (e.g. NV12 under `VK_EXT_image_drm_format_modifier`
    /// with disjoint Y and UV) must override.
    fn export_plane_handles(&self) -> Result<Vec<RhiExternalHandle>> {
        Ok(vec![self.export_handle()?])
    }
}

/// Extension trait for importing PixelBuffer from external handle.
pub trait RhiPixelBufferImport {
    /// Import a GPU buffer from a single external handle.
    fn from_external_handle(
        handle: RhiExternalHandle,
        width: u32,
        height: u32,
        format: super::PixelFormat,
    ) -> Result<Self>
    where
        Self: Sized;

    /// Import a multi-plane GPU buffer from one external handle per plane.
    ///
    /// Takes the handles by value: each is handed to the driver at its
    /// import or closed before that, so the caller holds nothing after the
    /// call whatever its outcome.
    ///
    /// The default implementation only accepts a single-plane input —
    /// backends that can't natively represent multiple planes still
    /// compile and refuse multi-plane input at runtime. Linux overrides
    /// with a real multi-plane import so the Rust surface-store path
    /// keeps feature parity with the polyglot Python and Deno shims.
    fn from_external_plane_handles(
        handles: Vec<RhiExternalHandle>,
        width: u32,
        height: u32,
        format: super::PixelFormat,
    ) -> Result<Self>
    where
        Self: Sized,
    {
        let mut handles = handles.into_iter();
        match (handles.next(), handles.next()) {
            (Some(only), None) => Self::from_external_handle(only, width, height, format),
            (None, _) => Err(crate::core::Error::Configuration(
                "from_external_plane_handles: empty plane vec".into(),
            )),
            _ => Err(crate::core::Error::NotSupported(
                "multi-plane import is only implemented on Linux today".into(),
            )),
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
impl RhiPixelBufferExport for super::PixelBuffer {
    /// Returns the natural handle type for the underlying allocation —
    /// `RhiExternalHandle::OpaqueHandle` for OPAQUE_FD-flavored buffers
    /// (see [`crate::vulkan::rhi::HostVulkanBuffer::new_exported_as_an_opaque_handle`]),
    /// `RhiExternalHandle::DmaBuf` otherwise on Linux. Callers dispatch on
    /// the returned variant.
    fn export_handle(&self) -> Result<RhiExternalHandle> {
        self.buffer_ref().inner.export_external_handle()
    }
}

#[cfg(target_os = "macos")]
impl RhiPixelBufferExport for super::PixelBuffer {
    /// A fresh send right to the IOSurface this buffer's memory is; refused
    /// for a buffer that is not IOSurface-backed.
    fn export_handle(&self) -> Result<RhiExternalHandle> {
        Ok(RhiExternalHandle::IOSurfaceMachPort {
            port: self
                .buffer_ref()
                .inner
                .export_iosurface_mach_send_right()?
                .into_raw_name(),
        })
    }
}

#[cfg(target_os = "macos")]
impl RhiPixelBufferImport for super::PixelBuffer {
    /// Import the IOSurface a Mach port names, zero-copy, as a `width`x
    /// `height` `format` pixel buffer. The port is consumed whatever the
    /// outcome.
    ///
    /// Refused, naming the numbers, when the extent is empty, when the
    /// format has no whole bytes per pixel, or when the surface's rows are
    /// not packed at `width` pixels — a padded surface would read at the
    /// wrong stride.
    fn from_external_handle(
        handle: RhiExternalHandle,
        width: u32,
        height: u32,
        format: super::PixelFormat,
    ) -> Result<Self> {
        let RhiExternalHandle::IOSurfaceMachPort { port } = handle;
        // SAFETY: the caller surrendered this send right to the import.
        let iosurface_port =
            unsafe { streamlib_surface_client::OwnedMachSendRight::from_raw_name(port) };
        let iosurface =
            objc2_io_surface::IOSurfaceRef::lookup_from_mach_port(iosurface_port.as_raw_name())
                .ok_or_else(|| {
                    crate::core::Error::Configuration(
                        "IOSurface import: the port names no IOSurface".into(),
                    )
                })?;
        drop(iosurface_port);

        let bytes_per_pixel = format.bits_per_pixel() / 8;
        if width == 0 || height == 0 || bytes_per_pixel == 0 {
            return Err(crate::core::Error::Configuration(format!(
                "IOSurface import: {width}x{height} {format:?} describes no whole-byte pixels"
            )));
        }
        let packed_bytes_per_row = u64::from(width) * u64::from(bytes_per_pixel);
        if iosurface.bytes_per_row() as u64 != packed_bytes_per_row {
            return Err(crate::core::Error::Configuration(format!(
                "IOSurface import: the surface's rows are {} bytes, and a {width}x{height} \
                 {format:?} pixel buffer packs them at {packed_bytes_per_row}",
                iosurface.bytes_per_row()
            )));
        }
        let vulkan_device = crate::vulkan::rhi::memory_and_buffers::vulkan_buffer::VULKAN_DEVICE_FOR_IMPORT
            .get()
            .ok_or_else(|| {
                crate::core::Error::NotSupported(
                    "IOSurface import: HostVulkanDevice not initialized (GpuDevice::new() not called)"
                        .into(),
                )
            })?;
        let vulkan_buffer = crate::vulkan::rhi::HostVulkanBuffer::from_iosurface_pages(
            vulkan_device,
            &iosurface,
            Some(packed_bytes_per_row * u64::from(height)),
        )?;
        Ok(Self::new(super::PixelBufferRef {
            inner: std::sync::Arc::new(vulkan_buffer),
            width,
            height,
            bytes_per_pixel,
            format,
        }))
    }
}

/// The planes one pixel buffer imports from, each with the size its exporter
/// stated.
#[cfg(any(target_os = "linux", target_os = "windows"))]
enum PlanesToImport {
    OneOpaqueHandle {
        opaque_handle: streamlib_consumer_rhi::opaque_handle::OwnedOpaqueHandle,
        stated_size: usize,
        exporting_allocation_memory_type_index: u32,
    },
    #[cfg(target_os = "linux")]
    DmaBufs(Vec<(std::os::fd::OwnedFd, usize)>),
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
impl PlanesToImport {
    /// Refused where there is no plane, or an opaque handle is one of several.
    fn from_plane_handles(handles: Vec<RhiExternalHandle>) -> Result<Self> {
        if handles.is_empty() {
            return Err(crate::core::Error::Configuration(
                "pixel buffer import: empty plane vec".into(),
            ));
        }
        let handles = match <[RhiExternalHandle; 1]>::try_from(handles) {
            Ok(
                [
                    RhiExternalHandle::OpaqueHandle {
                        opaque_handle,
                        size,
                        exporting_allocation_memory_type_index,
                    },
                ],
            ) => {
                return Ok(Self::OneOpaqueHandle {
                    opaque_handle,
                    stated_size: size,
                    exporting_allocation_memory_type_index,
                });
            }
            #[cfg(target_os = "linux")]
            Ok([RhiExternalHandle::DmaBuf { fd, size }]) => {
                return Ok(Self::DmaBufs(vec![(fd, size)]));
            }
            Err(handles) => handles,
        };
        let plane_count = handles.len();
        let one_is_an_opaque_handle = || {
            crate::core::Error::NotSupported(format!(
                "pixel buffer import: an opaque-handle pixel buffer imports as one plane, and \
                 this one has {plane_count} planes"
            ))
        };
        #[cfg(target_os = "windows")]
        return Err(one_is_an_opaque_handle());
        #[cfg(target_os = "linux")]
        handles
            .into_iter()
            .map(|handle| match handle {
                RhiExternalHandle::DmaBuf { fd, size } => Ok((fd, size)),
                RhiExternalHandle::OpaqueHandle { .. } => Err(one_is_an_opaque_handle()),
            })
            .collect::<Result<_>>()
            .map(Self::DmaBufs)
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
impl RhiPixelBufferImport for super::PixelBuffer {
    fn from_external_handle(
        handle: RhiExternalHandle,
        width: u32,
        height: u32,
        format: super::PixelFormat,
    ) -> Result<Self> {
        Self::from_external_plane_handles(vec![handle], width, height, format)
    }

    /// Import one DMA-BUF fd per plane, or one single-plane opaque handle at
    /// the exporter's memory type index.
    fn from_external_plane_handles(
        handles: Vec<RhiExternalHandle>,
        width: u32,
        height: u32,
        format: super::PixelFormat,
    ) -> Result<Self> {
        // Refused before the global Vulkan device or the pixel-format
        // machinery is touched, so the contract is unit-testable without a
        // live `HostVulkanDevice`.
        let planes = PlanesToImport::from_plane_handles(handles)?;

        let vulkan_device =
            crate::vulkan::rhi::memory_and_buffers::vulkan_buffer::VULKAN_DEVICE_FOR_IMPORT
                .get()
                .ok_or_else(|| {
                    crate::core::Error::NotSupported(
                        "pixel buffer import: HostVulkanDevice not initialized (GpuDevice::new() not called)"
                            .into(),
                    )
                })?;

        let bytes_per_pixel = format.bits_per_pixel() / 8;
        if bytes_per_pixel == 0 {
            return Err(crate::core::Error::Configuration(
                "pixel buffer import: unsupported pixel format (0 bits per pixel)".into(),
            ));
        }

        // A first plane that states no size is the whole packed picture.
        let packed_size = u64::from(width) * u64::from(height) * u64::from(bytes_per_pixel);
        let size_of_plane = |plane_index: usize, stated_size: usize| match stated_size {
            0 if plane_index == 0 && packed_size > 0 => Ok(packed_size),
            0 => Err(crate::core::Error::Configuration(format!(
                "pixel buffer import: plane {plane_index} has size=0 and cannot be derived"
            ))),
            stated_size => Ok(stated_size as u64),
        };
        let vulkan_buffer = match planes {
            PlanesToImport::OneOpaqueHandle {
                opaque_handle,
                stated_size,
                exporting_allocation_memory_type_index,
            } => {
                crate::vulkan::rhi::HostVulkanBuffer::from_opaque_handle_at_stated_memory_type_index(
                    vulkan_device,
                    opaque_handle,
                    size_of_plane(0, stated_size)?,
                    exporting_allocation_memory_type_index,
                )?
            }
            #[cfg(target_os = "linux")]
            PlanesToImport::DmaBufs(planes) => {
                let (plane_fds, stated_sizes): (Vec<_>, Vec<_>) = planes.into_iter().unzip();
                let plane_sizes = stated_sizes
                    .into_iter()
                    .enumerate()
                    .map(|(plane_index, stated_size)| size_of_plane(plane_index, stated_size))
                    .collect::<Result<Vec<_>>>()?;
                crate::vulkan::rhi::HostVulkanBuffer::from_dma_buf_fds(
                    vulkan_device,
                    plane_fds,
                    &plane_sizes,
                )?
            }
        };

        let pixel_buffer_ref = super::PixelBufferRef {
            inner: std::sync::Arc::new(vulkan_buffer),
            width,
            height,
            bytes_per_pixel,
            format,
        };

        Ok(super::PixelBuffer::new(pixel_buffer_ref))
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::core::rhi::plane_fd_under_test::PlaneFdUnderTest;

    /// An OPAQUE_FD pixel buffer imports as one plane; a handle set with an
    /// OPAQUE_FD plane among several is refused by name before any device is
    /// reached, and the refusal owns what it was handed: every plane fd, the
    /// DMA-BUF one included, is closed rather than left to no one.
    #[test]
    fn a_multi_plane_opaque_handle_import_is_refused_by_name_and_closes_every_plane_fd() {
        for second_plane_is_opaque_handle in [false, true] {
            let first_plane = PlaneFdUnderTest::mint();
            let second_plane = PlaneFdUnderTest::mint();
            let second_handle = if second_plane_is_opaque_handle {
                RhiExternalHandle::OpaqueHandle {
                    opaque_handle: second_plane.handed_over(),
                    size: 4096,
                    exporting_allocation_memory_type_index: 0,
                }
            } else {
                RhiExternalHandle::DmaBuf {
                    fd: second_plane.handed_over(),
                    size: 4096,
                }
            };
            let result =
                <super::super::PixelBuffer as RhiPixelBufferImport>::from_external_plane_handles(
                    vec![
                        RhiExternalHandle::OpaqueHandle {
                            opaque_handle: first_plane.handed_over(),
                            size: 4096,
                            exporting_allocation_memory_type_index: 0,
                        },
                        second_handle,
                    ],
                    1,
                    1,
                    super::super::PixelFormat::Bgra32,
                );
            match result {
                Err(crate::core::Error::NotSupported(msg)) => {
                    assert!(
                        msg.contains("opaque-handle pixel buffer imports as one plane"),
                        "the refusal must name the rule: {msg}"
                    );
                    assert!(
                        msg.contains("2 planes"),
                        "the refusal must name the count: {msg}"
                    );
                }
                other => panic!("expected NotSupported, got: {other:?}"),
            }
            assert!(
                first_plane.was_closed(),
                "the refusal left plane 0 open — no owner remains to close it"
            );
            assert!(
                second_plane.was_closed(),
                "the refusal left plane 1 open — no owner remains to close it"
            );
        }
    }
}
