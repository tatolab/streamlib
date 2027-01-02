// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which indices of one index buffer passed a draw's check since their bytes
//! last changed.

use std::ops::Range;

/// The most kinds of check one buffer remembers the indices of, each against
/// vertices of its own: past them the one longest unused is forgotten.
const MOST_KINDS_OF_CHECK_KEPT: usize = 8;

/// The most stretches apart one kind of check is remembered by: past them it
/// starts over.
const MOST_STRETCHES_KEPT: usize = 1024;

/// One range of indices a draw reads, with every value its check depends on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct IndexRangeChecked {
    pub(crate) read_start: u64,
    pub(crate) read_end: u64,
    pub(crate) index_byte_size: u64,
    pub(crate) vertex_offset: i32,
    pub(crate) vertices_readable: u64,
}

impl IndexRangeChecked {
    fn kind(&self) -> KindOfCheck {
        KindOfCheck {
            index_byte_size: self.index_byte_size,
            first_index_at: self.read_start % self.index_byte_size,
            vertex_offset: self.vertex_offset,
            vertices_readable: self.vertices_readable,
        }
    }
}

/// What the check of an index depends on beside its bytes: how they are
/// decoded, and the vertices it may name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct KindOfCheck {
    index_byte_size: u64,
    /// The byte of the buffer its first whole index starts at.
    first_index_at: u64,
    vertex_offset: i32,
    vertices_readable: u64,
}

impl KindOfCheck {
    /// The bytes of every index of this kind that reads any of `bytes`.
    fn indices_reading(&self, bytes: &Range<u64>) -> Range<u64> {
        let size = self.index_byte_size;
        // One index size on, so the first index may start before the buffer's first whole one.
        let start = (bytes.start + size - self.first_index_at) / size * size;
        let end = (bytes.end + size - self.first_index_at).next_multiple_of(size);
        let of_the_buffer = |byte: u64| (byte + self.first_index_at).saturating_sub(size);
        of_the_buffer(start)..of_the_buffer(end)
    }
}

/// The indices that passed, by the kind of check they passed, the kind used
/// last at the end, each in stretches of bytes that do not touch, in order.
#[derive(Debug, Default)]
pub(super) struct IndicesThatPassed(Vec<(KindOfCheck, Vec<Range<u64>>)>);

impl IndicesThatPassed {
    /// The stretches of `range` no check of its kind has passed.
    pub(super) fn parts_left_to_read(&self, range: &IndexRangeChecked) -> Vec<Range<u64>> {
        let kind = range.kind();
        let passed = self.0.iter().find(|(held, _)| *held == kind);
        let mut left = Vec::new();
        let mut read_to = range.read_start;
        for stretch in passed.map_or(&[][..], |(_, stretches)| stretches) {
            if stretch.end <= read_to {
                continue;
            }
            if range.read_end <= stretch.start {
                break;
            }
            if read_to < stretch.start {
                left.push(read_to..stretch.start);
            }
            read_to = stretch.end;
        }
        if read_to < range.read_end {
            left.push(read_to..range.read_end);
        }
        left
    }

    /// Every index of `range` passed.
    pub(super) fn remember(&mut self, range: &IndexRangeChecked) {
        let kind = range.kind();
        let held = self.0.iter().position(|(held, _)| *held == kind);
        let mut stretches = held.map_or_else(Vec::new, |held| self.0.remove(held).1);
        if range.read_start < range.read_end {
            let first = stretches.partition_point(|stretch| stretch.end < range.read_start);
            let past = stretches.partition_point(|stretch| stretch.start <= range.read_end);
            let joined = stretches[first..past]
                .iter()
                .fold(range.read_start..range.read_end, |joined, stretch| {
                    joined.start.min(stretch.start)..joined.end.max(stretch.end)
                });
            stretches.splice(first..past, [joined]);
        }
        if self.0.len() == MOST_KINDS_OF_CHECK_KEPT {
            self.0.remove(0);
        }
        self.0.push((kind, stretches));
    }

    /// `bytes` change: no index reading any of them has passed.
    pub(super) fn forget(&mut self, bytes: Range<u64>) {
        if bytes.is_empty() {
            return;
        }
        for (kind, stretches) in &mut self.0 {
            let gone = kind.indices_reading(&bytes);
            let first = stretches.partition_point(|stretch| stretch.end <= gone.start);
            let past = stretches.partition_point(|stretch| stretch.start < gone.end);
            let before = stretches[first..past]
                .first()
                .map(|stretch| stretch.start..gone.start);
            let after = stretches[first..past]
                .last()
                .map(|stretch| gone.end..stretch.end);
            let left = [before, after].into_iter().flatten();
            stretches.splice(first..past, left.filter(|stretch| !stretch.is_empty()));
            if stretches.len() > MOST_STRETCHES_KEPT {
                stretches.clear();
            }
        }
    }
}
