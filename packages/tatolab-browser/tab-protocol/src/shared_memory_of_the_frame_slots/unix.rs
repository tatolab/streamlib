// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};

/// The descriptor of the memory the host made.
pub type SharedMemoryHandedOver = OwnedFd;

/// Memory both sides map, mapped into this process.
pub(crate) struct MappedSharedMemory {
    descriptor: OwnedFd,
    mapped_base: *mut u8,
    byte_size: usize,
}

impl MappedSharedMemory {
    /// Make `byte_size` zeroed bytes, mapped for writing.
    pub(crate) fn create(byte_size: usize) -> std::io::Result<Self> {
        let descriptor = create_anonymous_shared_memory(byte_size)?;
        let mapped_base = map(&descriptor, byte_size, libc::PROT_READ | libc::PROT_WRITE)?;
        Ok(Self {
            descriptor,
            mapped_base,
            byte_size,
        })
    }

    /// Map all of the memory behind `descriptor`, for reading.
    pub(crate) fn map_handed_over(descriptor: SharedMemoryHandedOver) -> std::io::Result<Self> {
        let mut status = std::mem::MaybeUninit::<libc::stat>::uninit();
        // SAFETY: fstat on a descriptor this function owns.
        if unsafe { libc::fstat(descriptor.as_raw_fd(), status.as_mut_ptr()) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: fstat succeeded, so it filled `status`.
        let byte_size = usize::try_from(unsafe { status.assume_init() }.st_size)
            .map_err(std::io::Error::other)?;
        let mapped_base = map(&descriptor, byte_size, libc::PROT_READ)?;
        Ok(Self {
            descriptor,
            mapped_base,
            byte_size,
        })
    }

    pub(crate) fn mapped_base(&self) -> *mut u8 {
        self.mapped_base
    }

    pub(crate) fn byte_size(&self) -> usize {
        self.byte_size
    }

    pub(crate) fn descriptor(&self) -> RawFd {
        self.descriptor.as_raw_fd()
    }
}

impl Drop for MappedSharedMemory {
    fn drop(&mut self) {
        // SAFETY: unmaps exactly the mapping this value made.
        unsafe {
            libc::munmap(self.mapped_base.cast(), self.byte_size);
        }
    }
}

fn map(
    shared_memory: &OwnedFd,
    byte_size: usize,
    protection: libc::c_int,
) -> std::io::Result<*mut u8> {
    // SAFETY: a fresh shared mapping of a descriptor at least `byte_size` long.
    let mapped = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            byte_size,
            protection,
            libc::MAP_SHARED,
            shared_memory.as_raw_fd(),
            0,
        )
    };
    if mapped == libc::MAP_FAILED {
        return Err(std::io::Error::last_os_error());
    }
    Ok(mapped.cast())
}

#[cfg(target_os = "linux")]
fn create_anonymous_shared_memory(byte_size: usize) -> std::io::Result<OwnedFd> {
    // SAFETY: memfd_create with a static NUL-terminated name.
    let descriptor =
        unsafe { libc::memfd_create(c"tatolab-browser-frame-slots".as_ptr(), libc::MFD_CLOEXEC) };
    if descriptor < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: memfd_create returned a descriptor this function alone owns.
    let shared_memory = unsafe { OwnedFd::from_raw_fd(descriptor) };
    size(&shared_memory, byte_size)?;
    Ok(shared_memory)
}

#[cfg(target_os = "macos")]
fn create_anonymous_shared_memory(byte_size: usize) -> std::io::Result<OwnedFd> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT_SHARED_MEMORY_NUMBER: AtomicU64 = AtomicU64::new(0);
    // macOS bounds a POSIX shared memory name at 31 bytes.
    let name = std::ffi::CString::new(format!(
        "/tbfs.{}.{}",
        std::process::id(),
        NEXT_SHARED_MEMORY_NUMBER.fetch_add(1, Ordering::Relaxed)
    ))
    .map_err(|_| std::io::Error::other("a shared memory name holds a NUL"))?;
    // SAFETY: shm_open with a NUL-terminated name; the name is unlinked at
    // once, so only descriptors keep the memory.
    let descriptor = unsafe {
        libc::shm_open(
            name.as_ptr(),
            libc::O_RDWR | libc::O_CREAT | libc::O_EXCL,
            0o600 as libc::c_uint,
        )
    };
    if descriptor < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: as above.
    unsafe {
        libc::shm_unlink(name.as_ptr());
        libc::fcntl(descriptor, libc::F_SETFD, libc::FD_CLOEXEC);
    }
    // SAFETY: shm_open returned a descriptor this function alone owns.
    let shared_memory = unsafe { OwnedFd::from_raw_fd(descriptor) };
    size(&shared_memory, byte_size)?;
    Ok(shared_memory)
}

fn size(shared_memory: &OwnedFd, byte_size: usize) -> std::io::Result<()> {
    // SAFETY: ftruncate on a descriptor the caller owns.
    if unsafe { libc::ftruncate(shared_memory.as_raw_fd(), byte_size as libc::off_t) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}
