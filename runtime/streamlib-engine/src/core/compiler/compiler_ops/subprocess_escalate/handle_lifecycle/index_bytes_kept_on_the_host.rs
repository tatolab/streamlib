// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A host copy of every index buffer a helper holds, which a draw checks its
//! indices against.
//!
//! No host mapping reaches a geometry buffer's memory, so the check reads
//! this copy in ordinary memory instead. The refill writes both, and every
//! index that passed is remembered until its bytes change, so a frame drawing
//! a buffer part by part, or whole and in parts, reads each index once and a
//! refill has only those it wrote read again. From the moment a refill takes a
//! range of the copy until it reports the buffer written, the buffer may hold
//! bytes the copy does not. A refill that
//! fails, even after its write reached the GPU, leaves those bytes unconfirmed,
//! and every draw on the buffer is refused until a refill covering every
//! unconfirmed byte succeeds.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use crate::core::error::{Error, Result};
use crate::core::rhi::{IndexType, MeshesNamedInAVertexBuffer, StretchOfOneMesh};

/// The most draws one index buffer keeps the meshes of: past them it starts over.
const MOST_DRAWS_WHOSE_MESHES_ARE_KEPT: usize = 4096;

/// The most ways of reading one index buffer whose indices that passed are
/// remembered: past them the one remembered first is forgotten.
const MOST_WAYS_OF_READING_REMEMBERED: usize = 8;

/// The most stretches of one index buffer, read one way, remembered as passed
/// apart from each other: past them they are forgotten.
const MOST_STRETCHES_REMEMBERED_APART: usize = 4096;

/// One index buffer's bytes as the GPU holds them, and those of them that
/// passed a draw's check since they last changed.
struct IndexBytesOfOneBuffer {
    bytes: Vec<u8>,
    passed: Vec<IndicesPassed>,
    /// The bytes the refill in progress writes, from its taking them until it
    /// reports the buffer written; still here when the next refill begins, it
    /// failed.
    being_refilled: Option<Range<usize>>,
    /// The span of the bytes refills that failed may have left differing from
    /// the buffer, until a refill covering all of it succeeds.
    unconfirmed: Option<Range<usize>>,
    /// The meshes of draws that read it, while a recording counts each: kept
    /// until a refill of any byte one read.
    meshes_read: Vec<MeshesADrawReads>,
}

/// Indices a draw reads of an index buffer bound from byte `offset`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct IndicesADrawReads {
    pub(crate) offset: u64,
    pub(crate) index_type: IndexType,
    pub(crate) first_index: u32,
    pub(crate) index_count: u32,
    pub(crate) vertex_offset: i32,
}

impl IndicesADrawReads {
    fn bytes(&self) -> Range<u64> {
        let index_size = self.index_type.byte_size();
        let start = self.offset + u64::from(self.first_index) * index_size;
        start..start + u64::from(self.index_count) * index_size
    }
}

/// The meshes `reads` are of, by the names of them in `named`.
struct MeshesADrawReads {
    reads: IndicesADrawReads,
    named: Arc<MeshesNamedInAVertexBuffer>,
    stretches: Arc<[StretchOfOneMesh]>,
}

impl IndexBytesOfOneBuffer {
    /// Refuse the buffer `surface_id` names where a refill left it holding
    /// bytes the copy may not.
    fn refuse_bytes_not_known_to_match(&self, surface_id: &str) -> Result<()> {
        match self.span_not_known_to_match() {
            None => Ok(()),
            Some(span) => Err(Error::GpuError(format!(
                "index buffer {surface_id:?} may hold indices its host copy does not, as \
                 refills of bytes within {}..{} failed; it is drawn again once a refill of those \
                 bytes succeeds",
                span.start, span.end
            ))),
        }
    }

    /// The bytes `read` of the copy of the buffer `surface_id` names, refused
    /// where they do not fit it.
    fn bytes_at(&self, surface_id: &str, read: Range<u64>) -> Result<&[u8]> {
        usize::try_from(read.start)
            .ok()
            .zip(usize::try_from(read.end).ok())
            .and_then(|(start, end)| self.bytes.get(start..end))
            .ok_or_else(|| {
                Error::GpuError(format!(
                    "bytes {}..{} are not inside the host copy of index buffer {surface_id:?}, \
                     which holds {}",
                    read.start,
                    read.end,
                    self.bytes.len()
                ))
            })
    }

    /// The span of bytes the copy may not hold as the buffer does: those the
    /// refill in progress writes and those failed refills left unconfirmed.
    fn span_not_known_to_match(&self) -> Option<Range<usize>> {
        spanning(self.being_refilled.clone(), self.unconfirmed.clone())
    }
}

/// The range from the start of the earlier of `a` and `b` to the end of the
/// later, or whichever is there.
fn spanning(a: Option<Range<usize>>, b: Option<Range<usize>>) -> Option<Range<usize>> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.start.min(b.start)..a.end.max(b.end)),
        (a, b) => a.or(b),
    }
}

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
    fn way_of_reading(&self) -> WayOfReadingIndices {
        WayOfReadingIndices {
            index_byte_size: self.index_byte_size,
            first_index_starts_at: self.read_start % self.index_byte_size,
            vertex_offset: self.vertex_offset,
            vertices_readable: self.vertices_readable,
        }
    }
}

/// How a draw decodes the indices of a buffer and what it holds them against:
/// an index that passed read one way passes again only read the same way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct WayOfReadingIndices {
    index_byte_size: u64,
    /// The byte the buffer's first whole index starts at, read this way.
    first_index_starts_at: u64,
    vertex_offset: i32,
    vertices_readable: u64,
}

impl WayOfReadingIndices {
    /// The start of the index `byte` is in; 0 for a byte before the first.
    fn start_of_the_index_at(&self, byte: u64) -> u64 {
        byte.saturating_sub(
            (byte + self.index_byte_size - self.first_index_starts_at) % self.index_byte_size,
        )
    }
}

/// The indices of one buffer that passed, read one way, since their bytes last
/// changed: stretches of bytes in order, no two of them touching.
struct IndicesPassed {
    read: WayOfReadingIndices,
    stretches: Vec<Range<u64>>,
}

impl IndicesPassed {
    /// The parts of `range` that have not passed, in order.
    fn not_passed_of(&self, range: Range<u64>) -> Vec<Range<u64>> {
        let mut not_passed = Vec::new();
        let mut from = range.start;
        let first = self
            .stretches
            .partition_point(|stretch| stretch.end <= range.start);
        for stretch in &self.stretches[first..] {
            if stretch.start >= range.end {
                break;
            }
            if from < stretch.start {
                not_passed.push(from..stretch.start);
            }
            from = stretch.end;
        }
        if from < range.end {
            not_passed.push(from..range.end);
        }
        not_passed
    }

    /// Remember that all of `range` passed.
    fn note_passed(&mut self, mut range: Range<u64>) {
        if range.is_empty() {
            return;
        }
        let first = self
            .stretches
            .partition_point(|stretch| stretch.end < range.start);
        let end = self
            .stretches
            .partition_point(|stretch| stretch.start <= range.end);
        for joined in &self.stretches[first..end] {
            range = range.start.min(joined.start)..range.end.max(joined.end);
        }
        self.stretches.splice(first..end, [range]);
        if self.stretches.len() > MOST_STRETCHES_REMEMBERED_APART {
            self.stretches.clear();
        }
    }

    /// Forget every index any byte of which `refilled` writes.
    fn forget_those_in(&mut self, refilled: &Range<u64>) {
        if refilled.is_empty() {
            return;
        }
        let first = self
            .stretches
            .partition_point(|stretch| stretch.end <= refilled.start);
        let end = self
            .stretches
            .partition_point(|stretch| stretch.start < refilled.end);
        if first == end {
            return;
        }
        let before = self.stretches[first].start..self.read.start_of_the_index_at(refilled.start);
        let after = self.read.start_of_the_index_at(refilled.end - 1) + self.read.index_byte_size
            ..self.stretches[end - 1].end;
        self.stretches.splice(
            first..end,
            [before, after].into_iter().filter(|kept| !kept.is_empty()),
        );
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
                passed: Vec::new(),
                being_refilled: None,
                unconfirmed: None,
                meshes_read: Vec::new(),
            },
        );
    }

    /// The bytes `byte_offset..byte_offset + byte_count` of `surface_id`'s
    /// copy, which a refill writes before the buffer, or `None` when no copy
    /// is kept because the buffer holds no indices. Refused when a copy is
    /// kept and the range does not fit it, so the buffer never changes where
    /// its copy cannot. Forgets which indices of the range passed, and refuses every draw
    /// on the buffer until [`Self::refilled`] reports the buffer written; an
    /// earlier refill that never did leaves its bytes unconfirmed.
    pub(crate) fn host_copy_range_to_refill_forgetting_what_passed_there(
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
        let refilled = byte_offset as u64..(byte_offset + byte_count) as u64;
        for passed in &mut kept.passed {
            passed.forget_those_in(&refilled);
        }
        kept.meshes_read.retain(|meshes| {
            let read = meshes.reads.bytes();
            read.end <= byte_offset as u64 || (byte_offset + byte_count) as u64 <= read.start
        });
        let failed = kept
            .being_refilled
            .replace(byte_offset..byte_offset + byte_count);
        kept.unconfirmed = spanning(failed, kept.unconfirmed.take());
        Ok(Some(range))
    }

    /// The refill in progress of `surface_id` wrote the buffer and its copy
    /// alike: its bytes match again, and so do those failed refills left
    /// unconfirmed when it covered them all.
    pub(crate) fn refilled(&mut self, surface_id: &str) {
        if let Some(kept) = self.by_surface_id.get_mut(surface_id) {
            let Some(written) = kept.being_refilled.take() else {
                return;
            };
            if kept.unconfirmed.as_ref().is_some_and(|unconfirmed| {
                written.start <= unconfirmed.start && unconfirmed.end <= written.end
            }) {
                kept.unconfirmed = None;
            }
        }
    }

    /// Run `check` on the bytes of each part of `range` of `surface_id`'s copy
    /// that has not passed since it last changed, handing it how many of the
    /// range's indices lie before the part, and remember the range once all of
    /// it passed. Refused when no copy is kept, when a refill left the buffer
    /// holding bytes the copy may not, or when the range does not fit it.
    pub(crate) fn check_what_has_not_passed(
        &mut self,
        surface_id: &str,
        range: IndexRangeChecked,
        check: impl Fn(u64, &[u8]) -> Result<()>,
    ) -> Result<()> {
        let kept = self.by_surface_id.get_mut(surface_id).ok_or_else(|| {
            Error::GpuError(format!(
                "no host copy of index buffer {surface_id:?} is kept to check its indices against"
            ))
        })?;
        kept.refuse_bytes_not_known_to_match(surface_id)?;
        let (read, bytes) = (range.way_of_reading(), range.read_start..range.read_end);
        let place = kept.passed.iter().position(|passed| passed.read == read);
        let not_passed = match place {
            Some(place) => kept.passed[place].not_passed_of(bytes.clone()),
            None => vec![bytes.clone()],
        };
        if not_passed.is_empty() {
            return Ok(());
        }
        for part in not_passed {
            let indices_before = (part.start - range.read_start) / range.index_byte_size;
            check(indices_before, kept.bytes_at(surface_id, part)?)?;
        }
        let place = place.unwrap_or_else(|| {
            if kept.passed.len() >= MOST_WAYS_OF_READING_REMEMBERED {
                kept.passed.remove(0);
            }
            kept.passed.push(IndicesPassed {
                read,
                stretches: Vec::new(),
            });
            kept.passed.len() - 1
        });
        kept.passed[place].note_passed(bytes);
        Ok(())
    }

    /// The bytes `read` of `surface_id`'s copy, for a draw to read by. Refused
    /// when no copy is kept, when a refill left the buffer holding bytes the
    /// copy may not, or when they do not fit it.
    pub(crate) fn bytes_a_draw_may_read(
        &self,
        surface_id: &str,
        read: Range<u64>,
    ) -> Result<&[u8]> {
        let kept = self.by_surface_id.get(surface_id).ok_or_else(|| {
            Error::GpuError(format!(
                "no host copy of index buffer {surface_id:?} is kept to read"
            ))
        })?;
        kept.refuse_bytes_not_known_to_match(surface_id)?;
        kept.bytes_at(surface_id, read)
    }

    /// Which of the meshes `named` in the vertex buffer it pulls from a draw
    /// reading `reads` of `surface_id` draws, read out of the copy once until
    /// a refill changes any of it. Refused as [`Self::bytes_a_draw_may_read`]
    /// refuses.
    pub(crate) fn stretches_of_one_mesh(
        &mut self,
        surface_id: &str,
        reads: IndicesADrawReads,
        named: &Arc<MeshesNamedInAVertexBuffer>,
    ) -> Result<Arc<[StretchOfOneMesh]>> {
        let kept_before = self.by_surface_id.get(surface_id).and_then(|kept| {
            kept.meshes_read
                .iter()
                .find(|meshes| meshes.reads == reads && Arc::ptr_eq(&meshes.named, named))
        });
        if let Some(meshes) = kept_before {
            return Ok(Arc::clone(&meshes.stretches));
        }
        let indices = self.bytes_a_draw_may_read(surface_id, reads.bytes())?;
        let stretches_of = |indices: &mut dyn Iterator<Item = u32>| {
            named.stretches_of_one_mesh(reads.first_index, indices, reads.vertex_offset)
        };
        let stretches: Arc<[_]> = match reads.index_type {
            IndexType::Uint16 => stretches_of(
                &mut indices
                    .as_chunks()
                    .0
                    .iter()
                    .map(|bytes| u16::from_le_bytes(*bytes).into()),
            ),
            IndexType::Uint32 => stretches_of(
                &mut indices
                    .as_chunks()
                    .0
                    .iter()
                    .map(|bytes| u32::from_le_bytes(*bytes)),
            ),
        }
        .into();
        if let Some(kept) = self.by_surface_id.get_mut(surface_id) {
            if kept.meshes_read.len() >= MOST_DRAWS_WHOSE_MESHES_ARE_KEPT {
                kept.meshes_read.clear();
            }
            kept.meshes_read.push(MeshesADrawReads {
                reads,
                named: Arc::clone(named),
                stretches: Arc::clone(&stretches),
            });
        }
        Ok(stretches)
    }

    /// Drop the copy of `surface_id`, whose buffer was let go of.
    pub(crate) fn forget(&mut self, surface_id: &str) {
        self.by_surface_id.remove(surface_id);
    }
}
