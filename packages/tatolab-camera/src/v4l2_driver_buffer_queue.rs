// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The V4L2 calls that hand a capture device's buffers back and forth: queue one to be filled,
//! dequeue one filled, and stop the stream.

use v4l::buffer::Type;
use v4l::memory::Memory;
use v4l::v4l_sys::v4l2_buffer;
use v4l::v4l2;

pub(crate) fn v4l2_capture_buffer_description(index: u32) -> v4l2_buffer {
    v4l2_buffer {
        index,
        type_: Type::VideoCapture as u32,
        memory: Memory::Mmap as u32,
        // SAFETY: an all-zero `v4l2_buffer` is a valid request once its type
        // and memory are named.
        ..unsafe { std::mem::zeroed() }
    }
}

pub(crate) fn queue_a_driver_buffer(device: &v4l::Device, index: u32) -> std::io::Result<()> {
    let mut queued = v4l2_capture_buffer_description(index);
    // SAFETY: a live request on the stack and the device's open fd.
    unsafe {
        v4l2::ioctl(
            device.handle().fd(),
            v4l2::vidioc::VIDIOC_QBUF,
            std::ptr::from_mut(&mut queued).cast(),
        )
    }
}

pub(crate) fn stream_off(device: &v4l::Device) -> std::io::Result<()> {
    let mut buffer_type = Type::VideoCapture as u32;
    // SAFETY: a live request on the stack and the device's open fd.
    unsafe {
        v4l2::ioctl(
            device.handle().fd(),
            v4l2::vidioc::VIDIOC_STREAMOFF,
            std::ptr::from_mut(&mut buffer_type).cast(),
        )
    }
}

/// A buffer the driver filled: its index, flags, stamp and place in the device's sequence, which
/// counts every frame the device captured, so a gap is the frames it dropped.
pub(crate) struct FilledDriverBuffer {
    pub(crate) index: u32,
    pub(crate) flags: u32,
    pub(crate) timestamp: libc::timeval,
    pub(crate) sequence: u32,
}

pub(crate) fn dequeue_a_filled_buffer(device: &v4l::Device) -> std::io::Result<FilledDriverBuffer> {
    let mut dequeued = v4l2_capture_buffer_description(0);
    // SAFETY: a live request on the stack and the device's open fd.
    unsafe {
        v4l2::ioctl(
            device.handle().fd(),
            v4l2::vidioc::VIDIOC_DQBUF,
            std::ptr::from_mut(&mut dequeued).cast(),
        )
    }?;
    Ok(FilledDriverBuffer {
        index: dequeued.index,
        flags: dequeued.flags,
        timestamp: libc::timeval {
            tv_sec: dequeued.timestamp.tv_sec,
            tv_usec: dequeued.timestamp.tv_usec,
        },
        sequence: dequeued.sequence,
    })
}
