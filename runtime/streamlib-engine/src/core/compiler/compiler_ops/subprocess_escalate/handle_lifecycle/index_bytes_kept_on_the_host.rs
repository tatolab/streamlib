// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A host copy of every index buffer a helper holds, which a draw checks its
//! indices against.
//!
//! No host mapping reaches a geometry buffer's memory, so the check reads
//! this copy in ordinary memory instead. The refill writes both, and the last
//! range that passed is remembered until the bytes change. A range inside the
//! one remembered passes without a read and leaves it remembered, so a frame
//! drawing the whole buffer and a part of it reads neither again. From the
//! moment a refill takes a range of the copy until it reports the buffer
//! written, the buffer may hold bytes the copy does not. A refill that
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

/// One index buffer's bytes as the GPU holds them, and the last range of
/// them a draw was checked for since they last changed.
struct IndexBytesOfOneBuffer {
    bytes: Vec<u8>,
    checked: Option<IndexRangeChecked>,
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
    /// its copy cannot. Forgets the range last checked, and refuses every draw
    /// on the buffer until [`Self::refilled`] reports the buffer written; an
    /// earlier refill that never did leaves its bytes unconfirmed.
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

    /// Run `check` on the bytes `range` covers of `surface_id`'s copy, unless
    /// that range, or one covering it, passed since the bytes last changed,
    /// and remember it when it passes. Refused when no copy is kept, when a
    /// refill left the buffer holding bytes the copy may not, or when the range
    /// does not fit it.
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
        kept.refuse_bytes_not_known_to_match(surface_id)?;
        if kept.checked.is_some_and(|passed| passed.covers(&range)) {
            return Ok(());
        }
        check(kept.bytes_at(surface_id, range.read_start..range.read_end)?)?;
        kept.checked = Some(range);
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
