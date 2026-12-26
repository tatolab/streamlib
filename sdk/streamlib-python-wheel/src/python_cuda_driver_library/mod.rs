// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The calls of the CUDA driver library the pixel exchange makes, loaded at
//! first use.
//!
//! It is the driver's own library (`libcuda.so.1`, `nvcuda.dll`), which any
//! NVIDIA driver installs, and not the CUDA runtime library, whose file name
//! carries the CUDA version a PyTorch build brought. Pointers, streams and
//! device ordinals are the same in both, as the runtime library runs in the
//! driver's primary context.
//!
//! Only the symbols called here are looked up, so a driver older than the
//! bindings' CUDA version loads too.

use std::ffi::{CStr, c_char, c_int, c_uint, c_void};
use std::sync::OnceLock;

use cudarc::driver::sys;

/// Every call answers a `CUresult`, read as the integer it is: a driver newer
/// than the bindings answers codes their enum has no variant for.
type CudaDriverAnswer = c_int;

const CUDA_SUCCESS: CudaDriverAnswer = 0;

/// One GPU as the driver numbers it, with the primary context PyTorch and the
/// CUDA runtime library also work in.
#[derive(Clone, Copy)]
pub(crate) struct CudaDeviceInItsPrimaryContext {
    pub(crate) ordinal: i32,
    primary_context: sys::CUcontext,
}

// SAFETY: a context handle has no thread affinity; the driver binds it to a
// thread only through the current-context stack.
unsafe impl Send for CudaDeviceInItsPrimaryContext {}
unsafe impl Sync for CudaDeviceInItsPrimaryContext {}

macro_rules! cuda_driver_library {
    ($($(#[$documentation:meta])* $name:ident as $symbol:literal ( $($argument:ty),* );)*) => {
        /// The driver library's entry points, valid for the process's life: the
        /// library is never unloaded.
        pub(crate) struct CudaDriverLibrary {
            $($(#[$documentation])* $name: unsafe extern "C" fn($($argument),*) -> CudaDriverAnswer,)*
            /// The primary contexts retained, one per device imported on.
            retained_primary_contexts: parking_lot::Mutex<Vec<CudaDeviceInItsPrimaryContext>>,
        }

        impl CudaDriverLibrary {
            /// # Safety
            ///
            /// `library` must be the CUDA driver library, whose entry points
            /// have the signatures declared here.
            unsafe fn with_the_entry_points_of(
                library: &'static libloading::Library,
            ) -> Result<Self, String> {
                Ok(Self {
                    $($name: *unsafe { library.get(concat!($symbol, "\0").as_bytes()) }
                        .map_err(|missing| format!(
                            "the NVIDIA driver's CUDA library has no {}: {missing}; update the driver",
                            $symbol,
                        ))?,)*
                    retained_primary_contexts: parking_lot::Mutex::new(Vec::new()),
                })
            }
        }
    };
}

cuda_driver_library! {
    cu_init as "cuInit" (c_uint);
    cu_get_error_name as "cuGetErrorName" (CudaDriverAnswer, *mut *const c_char);
    cu_device_get_count as "cuDeviceGetCount" (*mut c_int);
    cu_device_get as "cuDeviceGet" (*mut sys::CUdevice, c_int);
    cu_device_get_uuid as "cuDeviceGetUuid" (*mut sys::CUuuid, sys::CUdevice);
    cu_device_primary_ctx_retain as "cuDevicePrimaryCtxRetain" (*mut sys::CUcontext, sys::CUdevice);
    cu_ctx_push_current as "cuCtxPushCurrent_v2" (sys::CUcontext);
    cu_ctx_pop_current as "cuCtxPopCurrent_v2" (*mut sys::CUcontext);
    cu_ctx_synchronize as "cuCtxSynchronize" ();
    cu_stream_synchronize as "cuStreamSynchronize" (sys::CUstream);
    cu_import_external_memory as "cuImportExternalMemory"
        (*mut sys::CUexternalMemory, *const sys::CUDA_EXTERNAL_MEMORY_HANDLE_DESC);
    cu_external_memory_get_mapped_buffer as "cuExternalMemoryGetMappedBuffer"
        (*mut sys::CUdeviceptr, sys::CUexternalMemory, *const sys::CUDA_EXTERNAL_MEMORY_BUFFER_DESC);
    cu_destroy_external_memory as "cuDestroyExternalMemory" (sys::CUexternalMemory);
    cu_mem_free as "cuMemFree_v2" (sys::CUdeviceptr);
    cu_pointer_get_attribute as "cuPointerGetAttribute"
        (*mut c_void, sys::CUpointer_attribute, sys::CUdeviceptr);
}

#[cfg(target_os = "linux")]
fn load_the_driver_library() -> Result<libloading::Library, libloading::Error> {
    // SAFETY: NVIDIA's driver library runs no code on load that needs more
    // than a live process.
    unsafe { libloading::Library::new("libcuda.so.1") }
}

/// Only from the system folder, where the driver installs it, so no folder on
/// the search path can stand in for it.
#[cfg(target_os = "windows")]
fn load_the_driver_library() -> Result<libloading::Library, libloading::Error> {
    use libloading::os::windows::{LOAD_LIBRARY_SEARCH_SYSTEM32, Library};
    // SAFETY: as on Linux.
    unsafe { Library::load_with_flags("nvcuda.dll", LOAD_LIBRARY_SEARCH_SYSTEM32) }
        .map(libloading::Library::from)
}

/// What `cuImportExternalMemory` imports a dedicated Vulkan allocation from.
fn the_descriptor_of_a_dedicated_allocation(
    #[cfg(target_os = "linux")] raw_handle: std::os::fd::RawFd,
    #[cfg(target_os = "windows")] raw_handle: std::os::windows::io::RawHandle,
    byte_size: u64,
) -> sys::CUDA_EXTERNAL_MEMORY_HANDLE_DESC {
    use sys::CUDA_EXTERNAL_MEMORY_HANDLE_DESC_st__bindgen_ty_1 as OpaqueHandle;
    use sys::CUexternalMemoryHandleType as OpaqueHandleType;

    #[cfg(target_os = "linux")]
    let (type_, handle) = (
        OpaqueHandleType::CU_EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_FD,
        OpaqueHandle { fd: raw_handle },
    );
    #[cfg(target_os = "windows")]
    let (type_, handle) = (
        OpaqueHandleType::CU_EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_WIN32,
        OpaqueHandle {
            win32: sys::CUDA_EXTERNAL_MEMORY_HANDLE_DESC_st__bindgen_ty_1__bindgen_ty_1 {
                handle: raw_handle,
                name: std::ptr::null(),
            },
        },
    );
    sys::CUDA_EXTERNAL_MEMORY_HANDLE_DESC {
        type_,
        handle,
        size: byte_size,
        flags: sys::CUDA_EXTERNAL_MEMORY_DEDICATED,
        reserved: [0; 16],
    }
}

impl CudaDriverLibrary {
    /// The driver library, loaded and initialized once for the process, or why
    /// this machine has none a device tensor can use.
    pub(crate) fn of_this_machine() -> Result<&'static Self, String> {
        static LOADED: OnceLock<Result<CudaDriverLibrary, String>> = OnceLock::new();
        LOADED
            .get_or_init(|| {
                let library = load_the_driver_library().map_err(|not_loaded| {
                    format!(
                        "this machine has no NVIDIA driver to load CUDA from ({not_loaded}); use \
                         the host mapping (`as_numpy`) instead"
                    )
                })?;
                // SAFETY: the library loaded is NVIDIA's driver library, and
                // leaking it keeps it loaded for the process.
                let driver =
                    unsafe { Self::with_the_entry_points_of(Box::leak(Box::new(library))) }?;
                // SAFETY: 0 is the one value the flags take.
                driver.refusal_of("cuInit", unsafe { (driver.cu_init)(0) })?;
                Ok(driver)
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    fn refusal_of(&self, call: &str, answer: CudaDriverAnswer) -> Result<(), String> {
        if answer == CUDA_SUCCESS {
            return Ok(());
        }
        let mut error_name: *const c_char = std::ptr::null();
        // SAFETY: it writes a pointer to a static string, or leaves null for a
        // code it does not know.
        let error_name = unsafe {
            (self.cu_get_error_name)(answer, &mut error_name);
            (!error_name.is_null()).then(|| CStr::from_ptr(error_name).to_string_lossy())
        };
        Err(match error_name {
            Some(error_name) => format!("{call}: {error_name} ({answer})"),
            None => format!("{call}: CUDA error {answer}"),
        })
    }

    /// The CUDA device whose UUID is `vulkan_device_uuid`, with its primary
    /// context retained for the process.
    ///
    /// A device picked any other way imports onto the wrong GPU of a machine
    /// with several, and answers garbage rather than an error.
    pub(crate) fn device_of_uuid(
        &self,
        vulkan_device_uuid: [u8; 16],
    ) -> Result<CudaDeviceInItsPrimaryContext, String> {
        let mut device_count: c_int = 0;
        // SAFETY: each call here writes through a pointer to a live local.
        self.refusal_of("cuDeviceGetCount", unsafe {
            (self.cu_device_get_count)(&mut device_count)
        })?;
        for ordinal in 0..device_count {
            let mut device: sys::CUdevice = 0;
            let mut uuid = sys::CUuuid { bytes: [0; 16] };
            let answered = unsafe {
                (self.cu_device_get)(&mut device, ordinal) == CUDA_SUCCESS
                    && (self.cu_device_get_uuid)(&mut uuid, device) == CUDA_SUCCESS
            };
            if answered && uuid.bytes.map(|byte| byte as u8) == vulkan_device_uuid {
                return self.primary_context_of(ordinal, device);
            }
        }
        Err(format!(
            "no CUDA device matches the exporting Vulkan device (UUID {vulkan_device_uuid:02x?}); \
             the GPU that owns this memory is not visible to CUDA"
        ))
    }

    /// Retained once per device and never released: PyTorch works in the same
    /// context, and the last release resets it.
    fn primary_context_of(
        &self,
        ordinal: i32,
        device: sys::CUdevice,
    ) -> Result<CudaDeviceInItsPrimaryContext, String> {
        let mut retained = self.retained_primary_contexts.lock();
        if let Some(already_retained) = retained.iter().find(|held| held.ordinal == ordinal) {
            return Ok(*already_retained);
        }
        let mut primary_context: sys::CUcontext = std::ptr::null_mut();
        // SAFETY: it writes the context through a pointer to a live local.
        self.refusal_of("cuDevicePrimaryCtxRetain", unsafe {
            (self.cu_device_primary_ctx_retain)(&mut primary_context, device)
        })?;
        let device_in_its_primary_context = CudaDeviceInItsPrimaryContext {
            ordinal,
            primary_context,
        };
        retained.push(device_in_its_primary_context);
        Ok(device_in_its_primary_context)
    }

    /// Run `calls` with `device`'s primary context current on this thread, and
    /// leave the thread with the context it had: it is the thread the node's
    /// own Python runs on.
    pub(crate) fn with_current<Answer>(
        &self,
        device: CudaDeviceInItsPrimaryContext,
        calls: impl FnOnce() -> Result<Answer, String>,
    ) -> Result<Answer, String> {
        // SAFETY: the primary context is retained for the process.
        self.refusal_of("cuCtxPushCurrent", unsafe {
            (self.cu_ctx_push_current)(device.primary_context)
        })?;
        let answer = calls();
        let mut popped: sys::CUcontext = std::ptr::null_mut();
        // SAFETY: it pops the context pushed above.
        let restored = self.refusal_of("cuCtxPopCurrent", unsafe {
            (self.cu_ctx_pop_current)(&mut popped)
        });
        answer.and_then(|answer| restored.map(|()| answer))
    }

    /// Wait for every stream of the current context.
    pub(crate) fn synchronize_the_current_context(&self) -> Result<(), String> {
        // SAFETY: it takes no argument.
        self.refusal_of("cuCtxSynchronize", unsafe { (self.cu_ctx_synchronize)() })
    }

    /// Wait for `stream`, a `cudaStream_t` or `CUstream` as an integer.
    ///
    /// # Safety
    ///
    /// `stream` must be a live stream of the current context.
    pub(crate) unsafe fn synchronize_stream(&self, stream: usize) -> Result<(), String> {
        self.refusal_of(
            &format!("cuStreamSynchronize of stream {stream:#x}"),
            unsafe { (self.cu_stream_synchronize)(stream as sys::CUstream) },
        )
    }

    /// Import the dedicated allocation behind an opaque handle into the current
    /// context. On Linux a success takes the fd; an NT handle is never taken.
    ///
    /// # Safety
    ///
    /// `raw_handle` must be a live opaque handle of a dedicated Vulkan
    /// allocation of at least `byte_size` bytes.
    pub(crate) unsafe fn import_a_dedicated_allocation(
        &self,
        #[cfg(target_os = "linux")] raw_handle: std::os::fd::RawFd,
        #[cfg(target_os = "windows")] raw_handle: std::os::windows::io::RawHandle,
        byte_size: u64,
    ) -> Result<sys::CUexternalMemory, String> {
        let described = the_descriptor_of_a_dedicated_allocation(raw_handle, byte_size);
        let mut external_memory: sys::CUexternalMemory = std::ptr::null_mut();
        self.refusal_of("cuImportExternalMemory", unsafe {
            (self.cu_import_external_memory)(&mut external_memory, &described)
        })?;
        Ok(external_memory)
    }

    /// Map all of `external_memory` as linear memory.
    ///
    /// # Safety
    ///
    /// `external_memory` must be a live import of at least `byte_size` bytes in
    /// the current context.
    pub(crate) unsafe fn map_external_memory(
        &self,
        external_memory: sys::CUexternalMemory,
        byte_size: u64,
    ) -> Result<sys::CUdeviceptr, String> {
        let described = sys::CUDA_EXTERNAL_MEMORY_BUFFER_DESC {
            offset: 0,
            size: byte_size,
            flags: 0,
            reserved: [0; 16],
        };
        let mut device_pointer: sys::CUdeviceptr = 0;
        self.refusal_of("cuExternalMemoryGetMappedBuffer", unsafe {
            (self.cu_external_memory_get_mapped_buffer)(
                &mut device_pointer,
                external_memory,
                &described,
            )
        })?;
        Ok(device_pointer)
    }

    /// The `CUmemorytype` of the memory behind `device_pointer`, as an integer.
    pub(crate) fn memory_type_of(&self, device_pointer: sys::CUdeviceptr) -> Result<u32, String> {
        let mut memory_type: c_uint = 0;
        // SAFETY: this attribute writes one unsigned int, and a pointer CUDA
        // does not know is refused.
        self.refusal_of("cuPointerGetAttribute", unsafe {
            (self.cu_pointer_get_attribute)(
                (&raw mut memory_type).cast(),
                sys::CUpointer_attribute::CU_POINTER_ATTRIBUTE_MEMORY_TYPE,
                device_pointer,
            )
        })?;
        Ok(memory_type)
    }

    /// Let go of an import and of the buffer mapped from it, which goes first,
    /// as CUDA asks. Both are tried, and the first refusal is answered.
    ///
    /// # Safety
    ///
    /// `external_memory` must be a live import and `mapped` the one buffer
    /// mapped from it, neither used by anything after this.
    pub(crate) unsafe fn let_go_of_external_memory(
        &self,
        external_memory: sys::CUexternalMemory,
        mapped: Option<sys::CUdeviceptr>,
    ) -> Result<(), String> {
        let unmapped = mapped.map_or(Ok(()), |device_pointer| {
            self.refusal_of("cuMemFree", unsafe { (self.cu_mem_free)(device_pointer) })
        });
        let destroyed = self.refusal_of("cuDestroyExternalMemory", unsafe {
            (self.cu_destroy_external_memory)(external_memory)
        });
        unmapped.and(destroyed)
    }
}

#[cfg(test)]
mod tests;
