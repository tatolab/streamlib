// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The fixed-size values a delta's arena carries for a pass, each a
//! `repr(C)` record of four-byte fields with no padding, read and written at
//! the offset a program's layout names through one reader and one writer.

use iceoryx2::prelude::*;

/// The counts one draw reads its vertices, indices and instances by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ZeroCopySend)]
#[type_name("FrameProgramDrawCounts")]
#[repr(C)]
pub struct FrameProgramDrawCounts {
    pub vertex_count: u32,
    pub first_vertex: u32,
    pub index_count: u32,
    pub first_index: u32,
    pub vertex_offset: i32,
    pub instance_count: u32,
    pub first_instance: u32,
    /// The first of the draw's index ranges read, where it names a buffer of
    /// them.
    pub first_range: u32,
    pub range_count: u32,
}

/// The viewport and scissor of one draw: the viewport's origin, size and
/// depth range as floats, then the scissor's origin and size.
#[derive(Clone, Copy, Debug, Default, PartialEq, ZeroCopySend)]
#[type_name("FrameProgramViewportScissor")]
#[repr(C)]
pub struct FrameProgramViewportScissor {
    pub viewport_x: f32,
    pub viewport_y: f32,
    pub viewport_width: f32,
    pub viewport_height: f32,
    pub viewport_min_depth: f32,
    pub viewport_max_depth: f32,
    pub scissor_x: i32,
    pub scissor_y: i32,
    pub scissor_width: u32,
    pub scissor_height: u32,
}

/// The group counts of one dispatch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ZeroCopySend)]
#[type_name("FrameProgramGroupCount")]
#[repr(C)]
pub struct FrameProgramGroupCount {
    pub x: u32,
    pub y: u32,
    pub z: u32,
}

impl From<(u32, u32, u32)> for FrameProgramGroupCount {
    /// The group counts `(x, y, z)`.
    fn from((x, y, z): (u32, u32, u32)) -> Self {
        Self { x, y, z }
    }
}

/// The bytes of a draw's counts in a delta's arena.
pub const FRAME_PROGRAM_DRAW_COUNTS_BYTES: usize = std::mem::size_of::<FrameProgramDrawCounts>();
/// The bytes of a draw's viewport and scissor in a delta's arena.
pub const FRAME_PROGRAM_VIEWPORT_SCISSOR_BYTES: usize =
    std::mem::size_of::<FrameProgramViewportScissor>();
/// The bytes of a dispatch's group counts in a delta's arena.
pub const FRAME_PROGRAM_GROUP_COUNT_BYTES: usize = std::mem::size_of::<FrameProgramGroupCount>();

mod sealed {
    pub trait Sealed {}
    impl Sealed for super::FrameProgramDrawCounts {}
    impl Sealed for super::FrameProgramViewportScissor {}
    impl Sealed for super::FrameProgramGroupCount {}
}

/// A value of a fixed size a delta's arena carries: one of the records of
/// this module, each of four-byte integers and floats with no padding, so
/// every bit pattern of its bytes is one of its values.
pub trait FrameProgramArenaValue: sealed::Sealed + Copy {
    /// The value at `offset` of `arena`; `None` where it does not end
    /// within `arena`.
    fn read_from_the_arena(arena: &[u8], offset: usize) -> Option<Self> {
        let end = offset.checked_add(std::mem::size_of::<Self>())?;
        let bytes = arena.get(offset..end)?;
        // SAFETY: `bytes` holds exactly `size_of::<Self>()` bytes; `Self` is
        // one of the sealed records, each `repr(C)` of four-byte integers and
        // floats with no padding (asserted below), so every bit pattern is a
        // value of it; the read is unaligned, as an arena offset may be.
        Some(unsafe { std::ptr::read_unaligned(bytes.as_ptr().cast::<Self>()) })
    }

    /// Write this value at `offset` of `arena`, answering whether it ends
    /// within `arena`; `arena` is left as it was where it does not.
    fn write_into_the_arena(self, arena: &mut [u8], offset: usize) -> bool {
        let Some(end) = offset.checked_add(std::mem::size_of::<Self>()) else {
            return false;
        };
        let Some(bytes) = arena.get_mut(offset..end) else {
            return false;
        };
        // SAFETY: `bytes` holds exactly `size_of::<Self>()` writable bytes,
        // and the write is unaligned, as an arena offset may be.
        unsafe { std::ptr::write_unaligned(bytes.as_mut_ptr().cast::<Self>(), self) };
        true
    }
}

impl FrameProgramArenaValue for FrameProgramDrawCounts {}
impl FrameProgramArenaValue for FrameProgramViewportScissor {}
impl FrameProgramArenaValue for FrameProgramGroupCount {}

const _: () = assert!(FRAME_PROGRAM_DRAW_COUNTS_BYTES == 9 * 4);
const _: () = assert!(std::mem::align_of::<FrameProgramDrawCounts>() == 4);
const _: () = assert!(FRAME_PROGRAM_VIEWPORT_SCISSOR_BYTES == 10 * 4);
const _: () = assert!(std::mem::align_of::<FrameProgramViewportScissor>() == 4);
const _: () = assert!(FRAME_PROGRAM_GROUP_COUNT_BYTES == 3 * 4);
const _: () = assert!(std::mem::align_of::<FrameProgramGroupCount>() == 4);
