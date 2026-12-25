// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The byte channel between a video codec node and the machine's video codec
//! host, and how a message on it carries handles to memory: a Unix socket
//! with file descriptors as `SCM_RIGHTS`, or a named pipe with the values of
//! handles the host opened in the node's process.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(all(test, target_os = "windows"))]
mod windows_tests;

#[cfg(target_os = "linux")]
use linux as this_platform;
#[cfg(target_os = "windows")]
use windows as this_platform;

pub use this_platform::{
    BorrowedMemoryHandle, VideoCodecHostListener, VideoCodecHostSocket,
    connect_to_the_video_codec_host,
};
pub(crate) use this_platform::{
    lend_a_memory_handle, read_a_length_prefix_and_the_handles_with_it,
    write_a_message_with_handles,
};
