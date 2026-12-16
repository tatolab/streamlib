// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A per-frame value written into a uniform buffer's declared bytes at
//! offsets, rather than taking the whole buffer: where it may be written,
//! checked as the program is declared, and the bytes it writes for a tick.

use std::sync::Arc;

use super::super::pass_lists::{UniformBufferBytesForOneTick, UniformBufferPatchedAt};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestUniformBufferPatchedAt;
use crate::core::error::{Error, Result};

/// Where `at` writes a per-frame value into the uniform buffer `name`,
/// declared with `declared_bytes` bytes; refused naming the buffer for a
/// value of no bytes or written at no offset, for one that ends past the
/// declared bytes at an offset, and for two offsets it would overlap at.
pub(super) fn patched_at_checked(
    name: &str,
    declared_bytes: usize,
    at: &EscalateRequestUniformBufferPatchedAt,
) -> Result<UniformBufferPatchedAt> {
    let EscalateRequestUniformBufferPatchedAt { offsets, bytes } = at;
    if *bytes == 0 {
        return Err(Error::GpuError(format!(
            "the per-frame value patched into uniform buffer `{name}` is 0 bytes; it takes at \
             least one"
        )));
    }
    if offsets.is_empty() {
        return Err(Error::GpuError(format!(
            "the per-frame value patched into uniform buffer `{name}` is written at no offset; \
             it takes at least one"
        )));
    }
    for offset in offsets {
        let end = u64::from(*offset) + u64::from(*bytes);
        if end > declared_bytes as u64 {
            return Err(Error::GpuError(format!(
                "the per-frame value patched into uniform buffer `{name}` at byte {offset} ends \
                 at byte {end}, past the {declared_bytes} bytes it was declared with"
            )));
        }
    }
    let mut sorted = offsets.clone();
    sorted.sort_unstable();
    if let Some(pair) = sorted
        .windows(2)
        .find(|pair| u64::from(pair[0]) + u64::from(*bytes) > u64::from(pair[1]))
    {
        return Err(Error::GpuError(format!(
            "the per-frame value patched into uniform buffer `{name}` at bytes {} and {} \
             overlaps itself; it is {bytes} bytes",
            pair[0], pair[1]
        )));
    }
    Ok(UniformBufferPatchedAt {
        offsets: Arc::from(offsets.as_slice()),
        bytes: *bytes,
    })
}

/// `declared`, a uniform buffer's declared bytes, with `value`'s bytes
/// written at each offset it names; `None` where one would end past them,
/// which a program declared with the offsets never names.
pub(super) fn patched_for_one_tick(
    declared: &[u8],
    value: &UniformBufferBytesForOneTick<'_>,
) -> Option<Vec<u8>> {
    let mut bytes = declared.to_vec();
    for offset in value.at.iter() {
        let start = *offset as usize;
        bytes
            .get_mut(start..start + value.bytes.len())?
            .copy_from_slice(value.bytes);
    }
    Some(bytes)
}
