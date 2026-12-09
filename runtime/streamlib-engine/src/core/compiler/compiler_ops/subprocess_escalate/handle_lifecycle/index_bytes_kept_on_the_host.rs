// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A host copy of every index buffer a helper holds, which a draw checks its
//! indices against.
//!
//! A geometry buffer's memory is write-combined for the CPU, so reads of it
//! are uncached; the check reads this copy in ordinary memory instead. The
//! refill writes both, and the last range that passed is remembered until the
//! bytes change. A range inside the one remembered passes without a read and
//! leaves it remembered, so a frame drawing the whole buffer and a part of it
//! reads neither again.

use std::collections::HashMap;

use crate::core::error::{Error, Result};

/// One index buffer's bytes as the GPU holds them, and the last range of
/// them a draw was checked for since they last changed.
struct IndexBytesOfOneBuffer {
    bytes: Vec<u8>,
    checked: Option<IndexRangeChecked>,
}

/// One range of indices a draw read, with every value its check depended on:
/// a draw reading the same range against the same vertices passes the same
/// check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct IndexRangeChecked {
    pub(crate) read_start: u64,
    pub(crate) read_end: u64,
    pub(crate) index_byte_size: u64,
    pub(crate) vertex_offset: i32,
    pub(crate) vertices_readable: u64,
}

impl IndexRangeChecked {
    /// Whether every index `range` reads was read by this check, decoded at
    /// the same size and against the same vertices.
    fn covers(&self, range: &IndexRangeChecked) -> bool {
        self.index_byte_size == range.index_byte_size
            && self.vertex_offset == range.vertex_offset
            && self.vertices_readable == range.vertices_readable
            && self.read_start <= range.read_start
            && range.read_end <= self.read_end
            && (range.read_start - self.read_start).is_multiple_of(self.index_byte_size)
    }
}

/// The host copies of every index buffer one helper holds, by surface id.
#[derive(Default)]
pub(crate) struct IndexBytesKeptOnTheHost {
    by_surface_id: HashMap<String, IndexBytesOfOneBuffer>,
}

impl IndexBytesKeptOnTheHost {
    /// Keep a copy of a new index buffer `surface_id`, every byte zero as the
    /// buffer starts.
    pub(crate) fn keep_a_zeroed_copy(&mut self, surface_id: &str, byte_size: usize) {
        self.by_surface_id.insert(
            surface_id.to_string(),
            IndexBytesOfOneBuffer {
                bytes: vec![0; byte_size],
                checked: None,
            },
        );
    }

    /// The bytes `byte_offset..byte_offset + byte_count` of `surface_id`'s
    /// copy, which a refill writes before the buffer, or `None` when no copy
    /// is kept because the buffer holds no indices. Refused when a copy is
    /// kept and the range does not fit it, so the buffer never changes where
    /// its copy cannot. Forgets the range last checked.
    pub(crate) fn host_copy_range_to_refill_forgetting_the_last_check(
        &mut self,
        surface_id: &str,
        byte_offset: usize,
        byte_count: usize,
    ) -> Result<Option<&mut [u8]>> {
        let Some(kept) = self.by_surface_id.get_mut(surface_id) else {
            return Ok(None);
        };
        let held = kept.bytes.len();
        let range = byte_offset
            .checked_add(byte_count)
            .and_then(|end| kept.bytes.get_mut(byte_offset..end))
            .ok_or_else(|| {
                Error::GpuError(format!(
                    "{byte_count} byte(s) from byte {byte_offset} do not fit the host copy of \
                     index buffer {surface_id:?}, which holds {held}"
                ))
            })?;
        kept.checked = None;
        Ok(Some(range))
    }

    /// Run `check` on the bytes `range` covers of `surface_id`'s copy, unless
    /// that range, or one covering it, passed since the bytes last changed,
    /// and remember it when it passes. Refused when no copy is kept or the
    /// range does not fit it.
    pub(crate) fn check_unless_already_passed(
        &mut self,
        surface_id: &str,
        range: IndexRangeChecked,
        check: impl FnOnce(&[u8]) -> Result<()>,
    ) -> Result<()> {
        let kept = self.by_surface_id.get_mut(surface_id).ok_or_else(|| {
            Error::GpuError(format!(
                "no host copy of index buffer {surface_id:?} is kept to check its indices against"
            ))
        })?;
        if kept.checked.is_some_and(|passed| passed.covers(&range)) {
            return Ok(());
        }
        let bytes = usize::try_from(range.read_start)
            .ok()
            .zip(usize::try_from(range.read_end).ok())
            .and_then(|(start, end)| kept.bytes.get(start..end))
            .ok_or_else(|| {
                Error::GpuError(format!(
                    "bytes {}..{} are not inside the host copy of index buffer {surface_id:?}, \
                     which holds {}",
                    range.read_start,
                    range.read_end,
                    kept.bytes.len()
                ))
            })?;
        check(bytes)?;
        kept.checked = Some(range);
        Ok(())
    }

    /// Drop the copy of `surface_id`, whose buffer was let go of.
    pub(crate) fn forget(&mut self, surface_id: &str) {
        self.by_surface_id.remove(surface_id);
    }
}
