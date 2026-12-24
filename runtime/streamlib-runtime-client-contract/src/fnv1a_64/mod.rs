// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

/// FNV-1a, 64-bit: a hash every build of every client computes alike, which
/// `std`'s hasher does not promise across toolchains.
pub(crate) fn fnv1a_64(bytes: &[u8]) -> u64 {
    const FNV_64_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_64_PRIME: u64 = 0x0000_0100_0000_01b3;
    bytes.iter().fold(FNV_64_OFFSET_BASIS, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(FNV_64_PRIME)
    })
}

#[cfg(test)]
mod tests;
