// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The device half of the pixel-exchange surface: handing CUDA a pointer
//! into memory the engine allocated, without a trip through host memory.
//!
//! The engine exports an opaque handle — an fd on Linux, an NT handle on
//! Windows — for a `StorageBuffer` it owns; CUDA
//! imports it with `cudaImportExternalMemory` and maps a device pointer
//! that aliases the same kernel allocation the `VkBuffer` is bound to.
//! Nothing is copied and CUDA never allocates — which is the whole point:
//! external native code receives memory in its own dialect, and Vulkan is
//! still written only by this engine.
//!
//! Three details are load-bearing and easy to get silently wrong.
//!
//! **Device binding.** The import must land on the GPU that owns the
//! memory, so the CUDA device is selected by matching
//! `cudaDeviceProp::uuid` against the exporting device's
//! `VkPhysicalDeviceIDProperties::deviceUUID`. Falling through to CUDA
//! device 0 works on every single-GPU rig and corrupts silently on a
//! multi-GPU one.
//!
//! **Handle ownership.** `cudaImportExternalMemory` takes an fd on success
//! and leaves it with the caller on failure, and never takes an NT handle.
//!
//! **Pointer classification.** A driver that downgraded the import to
//! pinned-host memory would still return a usable pointer, but a DLPack
//! capsule claiming `kDLCUDA` over it makes consumers issue device
//! copies against host memory. `cudaPointerGetAttributes` is what tells
//! the two apart, so the capsule reports what the driver actually did.

use std::ffi::c_void;

use cudarc::runtime::result as cuda_result;
use cudarc::runtime::result::external_memory;
use cudarc::runtime::sys;
use parking_lot::Mutex;
use streamlib_adapter_cuda::dlpack::{Device, DeviceType};
use streamlib_gpu_frame_import_client::SurfaceShareTransferredHandle;

/// A CUDA import of engine-owned memory, alive for as long as the
/// surface it came from.
pub(crate) struct CudaImportedSurface {
    external_memory: sys::cudaExternalMemory_t,
    device_pointer: u64,
    dlpack_device: Device,
}

// SAFETY: the CUDA handles are plain driver-owned pointers with no
// thread affinity — the runtime API is thread-safe, and the only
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
    fn drop(&mut self) {
        // Order matters and is not interchangeable: CUDA requires every
        // buffer mapped onto an external-memory object to be freed
        // *before* the object is destroyed. Freeing after — or not at
        // all — leaks the mapping and violates the destroy precondition.
        //
        // The owning device must be current first: both cleanup calls act
        // on the calling thread's device, and Drop can run on any thread —
        // a Python GC of a capsule, the memo sweep — that never bound this
        // GPU.
        //
        // SAFETY: `device_pointer` came from `get_mapped_buffer` on
        // `external_memory` and is freed exactly once; `external_memory`
        // came from a successful `cudaImportExternalMemory`, is destroyed
        // exactly once, and by this line has no mapped buffers left.
        unsafe {
            if let Err(bind_failure) = sys::cudaSetDevice(self.dlpack_device.device_id).result() {
                tracing::debug!(
                    ?bind_failure,
                    device_id = self.dlpack_device.device_id,
                    "cudaSetDevice before external-memory cleanup failed"
                );
            }
            if let Err(free_failure) = cuda_result::memory_free(self.device_pointer as *mut c_void)
            {
                tracing::debug!(?free_failure, "cudaFree of the mapped buffer failed");
            }
            if let Err(destroy_failure) =
                external_memory::destroy_external_memory(self.external_memory)
            {
                tracing::debug!(?destroy_failure, "cudaDestroyExternalMemory failed");
            }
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
        with_the_import_device_current(import, || match &named {
            // SAFETY: it takes no argument, and the import's device is current.
            None => unsafe { sys::cudaDeviceSynchronize() }
                .result()
                .map_err(|failure| format!("cudaDeviceSynchronize: {failure:?}")),
            Some(streams) => streams.iter().try_for_each(|&stream| {
                // SAFETY: the author named `stream` as a live stream of the
                // import's device, which is current, and keeps it until the
                // surface's writes are ordered.
                unsafe { sys::cudaStreamSynchronize(stream as sys::cudaStream_t) }
                    .result()
                    .map_err(|failure| {
                        format!("cudaStreamSynchronize of stream {stream:#x}: {failure:?}")
                    })
            }),
        })
    }
}

/// Run `synchronize` with the import's device current on this thread, in the
/// primary context the import (and torch) live in, and restore the device that
/// was: this runs on the thread user Python executes on, and leaving it
/// repointed would surprise a multi-GPU consumer.
fn with_the_import_device_current(
    import: &CudaImportedSurface,
    synchronize: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let device_ordinal = import.dlpack_device.device_id;
    let set_device = |ordinal: i32| {
        // SAFETY: it sets this thread's current device by ordinal, refusing
        // one that is not a device.
        unsafe { sys::cudaSetDevice(ordinal) }
            .result()
            .map_err(|failure| format!("cudaSetDevice({ordinal}): {failure:?}"))
    };
    let mut device_before_the_sync: i32 = 0;
    // SAFETY: it writes this thread's current device through a pointer to a
    // live local.
    unsafe { sys::cudaGetDevice(&mut device_before_the_sync) }
        .result()
        .map_err(|failure| format!("cudaGetDevice: {failure:?}"))?;
    set_device(device_ordinal)?;
    let synchronized = synchronize();
    if device_before_the_sync != device_ordinal {
        set_device(device_before_the_sync)?;
    }
    synchronized
}

/// Why a device export was not possible. Rendered straight into the
/// Python exception, so each variant says what to do about it.
pub(crate) fn cuda_unavailable_reason() -> Option<String> {
    // SAFETY: the probe only attempts the dlopen; it touches no CUDA state.
    if !unsafe { sys::is_culib_present() } {
        return Some(
            "the CUDA runtime library is not loadable: a CUDA build of PyTorch brings it, as the CUDA \
             toolkit does, and it needs an NVIDIA driver; import PyTorch first, or use the host \
             mapping (`as_numpy`) instead"
                .to_string(),
        );
    }
    None
}

/// Select the CUDA device whose UUID matches the exporting Vulkan
/// device, and make it current.
///
/// The UUID match is the entire device-binding contract. A silent
/// fall-through to device 0 would import the memory onto the wrong GPU
/// on a multi-GPU rig and produce garbage rather than an error.
fn bind_cuda_device_by_uuid(vulkan_device_uuid: [u8; 16]) -> Result<i32, String> {
    let device_count = unsafe {
        let mut count: i32 = 0;
        sys::cudaGetDeviceCount(&mut count)
            .result()
            .map_err(|failure| format!("cudaGetDeviceCount: {failure:?}"))?;
        count
    };
    for ordinal in 0..device_count {
        let properties = unsafe {
            let mut properties = std::mem::MaybeUninit::<sys::cudaDeviceProp>::zeroed();
            if sys::cudaGetDeviceProperties_v2(properties.as_mut_ptr(), ordinal)
                .result()
                .is_err()
            {
                continue;
            }
            properties.assume_init()
        };
        let cuda_uuid: [u8; 16] = properties.uuid.bytes.map(|signed_byte| signed_byte as u8);
        if cuda_uuid == vulkan_device_uuid {
            unsafe {
                sys::cudaSetDevice(ordinal)
                    .result()
                    .map_err(|failure| format!("cudaSetDevice({ordinal}): {failure:?}"))?;
            }
            return Ok(ordinal);
        }
    }
    Err(format!(
        "no CUDA device matches the exporting Vulkan device (UUID {vulkan_device_uuid:02x?}); \
         the GPU that owns this memory is not visible to CUDA"
    ))
}

/// Give the memory behind `opaque_fd` to CUDA, which takes the fd only when the
/// import succeeds; a refused one is closed here.
#[cfg(target_os = "linux")]
fn adopt_exported_memory(
    opaque_fd: SurfaceShareTransferredHandle,
    byte_size: u64,
) -> Result<sys::cudaExternalMemory_t, cuda_result::RuntimeError> {
    use std::os::fd::{AsRawFd as _, IntoRawFd as _};
    // SAFETY: the fd is live, and names engine memory of at least `byte_size`
    // bytes. `opaque_fd` owns it until the import took it.
    let external_memory = unsafe {
        external_memory::import_external_memory_opaque_fd(opaque_fd.as_raw_fd(), byte_size)
    }?;
    let _taken_by_cuda = opaque_fd.into_raw_fd();
    Ok(external_memory)
}

/// Give the memory behind `opaque_win32_handle` to CUDA, which keeps the memory
/// and never the handle, so the handle is closed here either way.
#[cfg(target_os = "windows")]
fn adopt_exported_memory(
    opaque_win32_handle: SurfaceShareTransferredHandle,
    byte_size: u64,
) -> Result<sys::cudaExternalMemory_t, cuda_result::RuntimeError> {
    use std::os::windows::io::AsRawHandle as _;
    // SAFETY: the handle is live through the call, and names engine memory of at
    // least `byte_size` bytes.
    unsafe {
        external_memory::import_external_memory_opaque_win32(
            opaque_win32_handle.as_raw_handle(),
            byte_size,
        )
    }
}

/// Import engine-exported memory into CUDA and map a device pointer over it.
pub(crate) fn import_exported_memory_into_cuda(
    exported_memory: SurfaceShareTransferredHandle,
    byte_size: u64,
    vulkan_device_uuid: [u8; 16],
) -> Result<CudaImportedSurface, String> {
    if let Some(reason) = cuda_unavailable_reason() {
        return Err(reason);
    }
    let device_ordinal = bind_cuda_device_by_uuid(vulkan_device_uuid)?;

    let external_memory = adopt_exported_memory(exported_memory, byte_size)
        .map_err(|import_failure| format!("cudaImportExternalMemory: {import_failure:?}"))?;

    // SAFETY: the flat-pointer mapping helper; the returned pointer
    // aliases the memory the exported `VkBuffer` is bound to and stays
    // valid until `cudaDestroyExternalMemory`.
    let device_pointer =
        match unsafe { external_memory::get_mapped_buffer(external_memory, 0, byte_size) } {
            Ok(pointer) => pointer as u64,
            Err(mapping_failure) => {
                let _ = unsafe { external_memory::destroy_external_memory(external_memory) };
                return Err(format!(
                    "cudaExternalMemoryGetMappedBuffer: {mapping_failure:?}"
                ));
            }
        };

    let dlpack_device_type = match classify_device_pointer(device_pointer) {
        Ok(device_type) => device_type,
        Err(classification_failure) => {
            // The mapping exists by this point, so it has to go before the
            // object it was mapped onto — same order as `Drop`.
            unsafe {
                let _ = cuda_result::memory_free(device_pointer as *mut c_void);
                let _ = external_memory::destroy_external_memory(external_memory);
            }
            return Err(classification_failure);
        }
    };

    Ok(CudaImportedSurface {
        external_memory,
        device_pointer,
        dlpack_device: Device {
            device_type: dlpack_device_type,
            device_id: device_ordinal,
        },
    })
}

/// Ask the driver what kind of memory the imported pointer actually is.
fn classify_device_pointer(device_pointer: u64) -> Result<DeviceType, String> {
    // SAFETY: sound only because the driver fully writes the struct when
    // the call succeeds — `assume_init` runs strictly after `.result()?`.
    let attributes = unsafe {
        let mut attributes = std::mem::MaybeUninit::<sys::cudaPointerAttributes>::uninit();
        sys::cudaPointerGetAttributes(
            attributes.as_mut_ptr(),
            device_pointer as *const std::ffi::c_void,
        )
        .result()
        .map_err(|failure| format!("cudaPointerGetAttributes: {failure:?}"))?;
        attributes.assume_init()
    };
    match attributes.type_ {
        sys::cudaMemoryType::cudaMemoryTypeDevice => Ok(DeviceType::Cuda),
        sys::cudaMemoryType::cudaMemoryTypeHost => Ok(DeviceType::CudaHost),
        unexpected => Err(format!(
            "the imported pointer is {unexpected:?} — neither device nor pinned-host memory, so \
             no DLPack device type describes it. This is a driver-level surprise, not a usage \
             error; do not paper over it by assuming kDLCUDA."
        )),
    }
}
