// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The device half of the pixel-exchange surface: handing CUDA a pointer
//! into memory the engine allocated, without a trip through host memory.
//!
//! The engine exports an opaque handle — an fd on Linux, an NT handle on
//! Windows — for a `StorageBuffer` it owns; CUDA
//! imports it with `cuImportExternalMemory` and maps a device pointer
//! that aliases the same kernel allocation the `VkBuffer` is bound to.
//! Nothing is copied and CUDA never allocates — which is the whole point:
//! external native code receives memory in its own dialect, and Vulkan is
//! still written only by this engine.
//!
//! Three details are load-bearing and easy to get silently wrong.
//!
//! **Device binding.** The import must land on the GPU that owns the
//! memory, so the CUDA device is selected by matching
//! `cuDeviceGetUuid` against the exporting device's
//! `VkPhysicalDeviceIDProperties::deviceUUID`. Falling through to CUDA
//! device 0 works on every single-GPU rig and corrupts silently on a
//! multi-GPU one.
//!
//! **Handle ownership.** `cuImportExternalMemory` takes an fd on success
//! and leaves it with the caller on failure, and never takes an NT handle.
//!
//! **Pointer classification.** A driver that downgraded the import to
//! pinned-host memory would still return a usable pointer, but a DLPack
//! capsule claiming `kDLCUDA` over it makes consumers issue device
//! copies against host memory. `cuPointerGetAttribute` is what tells
//! the two apart, so the capsule reports what the driver actually did.

use cudarc::driver::sys;
use parking_lot::Mutex;
use streamlib_adapter_cuda::dlpack::{Device, DeviceType};
use streamlib_gpu_frame_import_client::SurfaceShareTransferredHandle;

use crate::python_cuda_driver_library::{CudaDeviceInItsPrimaryContext, CudaDriverLibrary};

/// A CUDA import of engine-owned memory, alive for as long as the
/// surface it came from.
pub(crate) struct CudaImportedSurface {
    driver: &'static CudaDriverLibrary,
    device: CudaDeviceInItsPrimaryContext,
    external_memory: sys::CUexternalMemory,
    device_pointer: sys::CUdeviceptr,
    dlpack_device: Device,
}

// SAFETY: the CUDA handles are plain driver-owned pointers with no
// thread affinity — the driver API is thread-safe, and the only
// operation this type performs on them is a destroy in `Drop`.
unsafe impl Send for CudaImportedSurface {}
unsafe impl Sync for CudaImportedSurface {}

impl CudaImportedSurface {
    pub(crate) fn device_pointer(&self) -> u64 {
        self.device_pointer
    }

    /// What the driver actually produced — `kDLCUDA` for true device
    /// memory, `kDLCUDAHost` if it classified the import as pinned host.
    pub(crate) fn dlpack_device(&self) -> Device {
        self.dlpack_device
    }
}

impl Drop for CudaImportedSurface {
    /// The mapping goes before the memory it is mapped from, as CUDA asks.
    fn drop(&mut self) {
        let let_go = self.driver.with_current(self.device, || {
            // SAFETY: both came from this import, are let go of once, and
            // nothing uses the pointer past the last share of the surface.
            unsafe {
                let unmapped = self.driver.unmap_external_memory(self.device_pointer);
                let destroyed = self.driver.destroy_external_memory(self.external_memory);
                unmapped.and(destroyed)
            }
        });
        if let Err(not_let_go) = let_go {
            tracing::debug!(%not_let_go, "a CUDA import was not let go of");
        }
    }
}

/// The CUDA streams that write one surface's device tensors, where its author
/// named them.
#[derive(Default)]
pub(crate) struct CudaStreamsWritingOneSurface {
    /// `None` until the author names them: a write can ride any stream.
    named: Mutex<Option<Vec<usize>>>,
}

impl CudaStreamsWritingOneSurface {
    /// Take `streams`, each a `cudaStream_t` as an integer, as every stream
    /// that writes the surface, in place of those named before.
    pub(crate) fn name(&self, streams: Vec<usize>) {
        *self.named.lock() = Some(streams);
    }

    /// Wait until the writes taken through `import` have retired: those of the
    /// streams named, or of every stream on its device where none was.
    ///
    /// The engine reads the memory with Vulkan, while a consumer's writes ride
    /// whatever CUDA stream it chose — torch's own, typically — and no fence
    /// connects the two APIs. Whatever hands the memory on calls this first,
    /// so the engine reads finished pixels rather than a torn frame; without
    /// it every consumer would owe a `torch.cuda.synchronize()` the API never
    /// asked for.
    ///
    /// With no stream named it is not for use beside a CUDA graph capture on
    /// the device, by any thread: CUDA can refuse to synchronize a device with
    /// a stream in capture, which fails this, and the attempt can invalidate
    /// the capture. Naming the streams leaves every other one alone.
    pub(crate) fn wait_until_their_writes_retired(
        &self,
        import: &CudaImportedSurface,
    ) -> Result<(), String> {
        let named = self.named.lock().clone();
        let driver = import.driver;
        driver.with_current(import.device, || match &named {
            None => driver.synchronize_the_current_context(),
            // SAFETY: the author named each as a live stream of the import's
            // device, whose context is current, and keeps it until the
            // surface's writes are ordered.
            Some(streams) => streams
                .iter()
                .try_for_each(|&stream| unsafe { driver.synchronize_stream(stream) }),
        })
    }
}

/// Give the memory behind `opaque_fd` to CUDA, which takes the fd only when the
/// import succeeds; a refused one is closed here.
#[cfg(target_os = "linux")]
fn adopt_exported_memory(
    driver: &CudaDriverLibrary,
    opaque_fd: SurfaceShareTransferredHandle,
    byte_size: u64,
) -> Result<sys::CUexternalMemory, String> {
    use std::os::fd::{AsRawFd as _, IntoRawFd as _};
    // SAFETY: the fd is live, and names a dedicated allocation of the engine of
    // at least `byte_size` bytes. `opaque_fd` owns it until the import took it.
    let external_memory =
        unsafe { driver.import_a_dedicated_allocation(opaque_fd.as_raw_fd(), byte_size) }?;
    let _taken_by_cuda = opaque_fd.into_raw_fd();
    Ok(external_memory)
}

/// Give the memory behind `opaque_win32_handle` to CUDA, which keeps the memory
/// and never the handle, so the handle is closed here either way.
#[cfg(target_os = "windows")]
fn adopt_exported_memory(
    driver: &CudaDriverLibrary,
    opaque_win32_handle: SurfaceShareTransferredHandle,
    byte_size: u64,
) -> Result<sys::CUexternalMemory, String> {
    use std::os::windows::io::AsRawHandle as _;
    // SAFETY: the handle is live through the call, and names a dedicated
    // allocation of the engine of at least `byte_size` bytes.
    unsafe { driver.import_a_dedicated_allocation(opaque_win32_handle.as_raw_handle(), byte_size) }
}

/// Import engine-exported memory into CUDA and map a device pointer over it.
pub(crate) fn import_exported_memory_into_cuda(
    exported_memory: SurfaceShareTransferredHandle,
    byte_size: u64,
    vulkan_device_uuid: [u8; 16],
) -> Result<CudaImportedSurface, String> {
    let driver = CudaDriverLibrary::of_this_machine()?;
    let device = driver.device_of_uuid(vulkan_device_uuid)?;
    driver.with_current(device, || {
        let external_memory = adopt_exported_memory(driver, exported_memory, byte_size)?;
        // SAFETY: the import above is live, spans `byte_size` bytes and lives in
        // the current context.
        let mapped = unsafe { driver.map_external_memory(external_memory, byte_size) };
        let classified = mapped.clone().and_then(|device_pointer| {
            dlpack_device_type_of(driver.memory_type_of(device_pointer)?)
                .map(|device_type| (device_pointer, device_type))
        });
        match classified {
            Ok((device_pointer, device_type)) => Ok(CudaImportedSurface {
                driver,
                device,
                external_memory,
                device_pointer,
                dlpack_device: Device {
                    device_type,
                    device_id: device.ordinal,
                },
            }),
            Err(refusal) => {
                // SAFETY: nothing was handed the mapping, which goes before the
                // memory it is mapped from.
                unsafe {
                    if let Ok(device_pointer) = mapped {
                        let _ = driver.unmap_external_memory(device_pointer);
                    }
                    let _ = driver.destroy_external_memory(external_memory);
                }
                Err(refusal)
            }
        }
    })
}

/// The DLPack device type of memory the driver calls `cuda_memory_type`, a
/// `CUmemorytype`.
fn dlpack_device_type_of(cuda_memory_type: u32) -> Result<DeviceType, String> {
    const HOST: u32 = sys::CUmemorytype::CU_MEMORYTYPE_HOST as u32;
    const DEVICE: u32 = sys::CUmemorytype::CU_MEMORYTYPE_DEVICE as u32;
    match cuda_memory_type {
        DEVICE => Ok(DeviceType::Cuda),
        HOST => Ok(DeviceType::CudaHost),
        unexpected => Err(format!(
            "CUDA calls the imported memory type {unexpected}, neither device nor pinned-host \
             memory, so no DLPack device type describes it"
        )),
    }
}
