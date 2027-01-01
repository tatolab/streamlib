// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::GpuPoolClaimantColumn;

#[test]
fn a_claim_taken_through_an_adopted_handle_holds_the_creators_row() {
    let created = GpuPoolClaimTableFileMapping::create("adopted-claims").unwrap();
    let adopted = GpuPoolClaimTableFileMapping::adopt(
        created.handle_to_share().try_clone_to_owned().unwrap(),
    )
    .unwrap();
    created.rows()[5].publish_generation(9);

    adopted.rows()[5]
        .claim_frame(GpuPoolClaimantColumn::at(1).unwrap(), 9)
        .unwrap();

    assert!(created.rows()[5].is_claimed());
    assert!(!created.rows()[4].is_claimed());
}

#[test]
fn a_mapping_smaller_than_one_table_is_refused() {
    // SAFETY: an unnamed one-byte mapping of the paging file.
    let raw = unsafe {
        CreateFileMappingW(
            INVALID_HANDLE_VALUE,
            std::ptr::null(),
            PAGE_READWRITE,
            0,
            1,
            std::ptr::null(),
        )
    };
    assert!(!raw.is_null());
    // SAFETY: CreateFileMappingW returned a fresh handle.
    let too_small = unsafe { OwnedHandle::from_raw_handle(raw) };

    let refusal = GpuPoolClaimTableFileMapping::adopt(too_small)
        .err()
        .unwrap();

    assert!(refusal.to_string().contains("MapViewOfFile"), "{refusal}");
}
