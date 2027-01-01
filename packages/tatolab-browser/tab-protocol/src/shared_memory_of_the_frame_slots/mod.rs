// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The memory a tab's frame slots sit in, made by the host and mapped by the
//! node: from the descriptor the host attached on Linux and macOS, by the name
//! the host sent on Windows.

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
pub(crate) use unix::MappedSharedMemory;
#[cfg(unix)]
pub use unix::SharedMemoryHandedOver;
#[cfg(windows)]
pub(crate) use windows::MappedSharedMemory;
#[cfg(windows)]
pub use windows::SharedMemoryHandedOver;

// SAFETY: the mapping is plain shared memory; which side writes a slot when
// is the protocol's, never this type's, to keep.
unsafe impl Send for MappedSharedMemory {}
// SAFETY: as above.
unsafe impl Sync for MappedSharedMemory {}
