// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Checking a surface out, releasing a check-out, and looking a surface up.

use super::*;

/// `check_out` is `lookup` plus a claim: the surface is pinned against
/// producer reuse until this connection releases it or drops.
///
/// A peer that states it holds its own import of a published frame's pool
/// slot gets the frame's metadata and no handle. Either way the retired-frame
/// refusal answers first, and a lease that cannot be recorded refuses the
/// checkout outright: handing a consumer memory the pool believes is free is
/// exactly the silent wrongness the lease exists to remove.
///
/// The checkout is answered once the engine has waited for every write of the
/// surface submitted before it, with the layout the latest of them left the
/// surface in. Its handles are taken only after that wait, from the very
/// registration it began on, so a release or a registration made anew while
/// it waits refuses it.
///
/// `peer_process_id` is the process asking, `None` where it could not be
/// named: such a one is told it acquired nothing.
pub(in crate::linux_and_windows_surface_share::surface_share_service) fn handle_check_out(
    state: &SurfaceShareState,
    request: &serde_json::Value,
    lease_holder: SurfaceCheckOutLeaseHolderId,
    peer_process_id: Option<u32>,
    pool_slot_keys_handed_memory: &mut PoolSlotKeysHandedMemoryOnThisConnection,
) -> (serde_json::Value, Vec<SurfaceHandleInTheTable>) {
    let Some(surface_id) = requested_surface_id(request) else {
        return (
            serde_json::json!({"error": "missing surface_id"}),
            Vec::new(),
        );
    };
    if let Some(refusal) = refusal_of_a_retired_frame_id(state.check_out_leases(), surface_id) {
        return (refusal, Vec::new());
    }
    let Some(registration_number) = state.registration_number_of(surface_id) else {
        return (
            serde_json::json!({"error": "surface not found"}),
            Vec::new(),
        );
    };
    let layout_the_latest_write_left = match state.engine_gpu() {
        Some(engine_gpu) => {
            match engine_gpu.wait_for_every_write_submitted_to_the_surface(surface_id) {
                Ok(layout_the_latest_write_left) => layout_the_latest_write_left,
                Err(unwritten) => {
                    let refusal = RefusalOfACheckOutThatWaitedForItsWrites::Unwritten {
                        surface_id: surface_id.to_string(),
                        unwritten,
                    };
                    return (refusal_of_a_check_out(refusal.into()), Vec::new());
                }
            }
        }
        None => None,
    };
    let published_pool_slot = pool_slot_of_a_published_frame_id(surface_id);
    let peer_holds_the_pool_slot_import = published_pool_slot.is_some()
        && request
            .get(SURFACE_SHARE_HOLDS_POOL_SLOT_IMPORT_FIELD)
            .and_then(|value| value.as_bool())
            .unwrap_or(false);

    let mut checkout = match state.check_out_one_registration(surface_id, Some(registration_number))
    {
        Ok(checked_out) => checked_out,
        Err(refusal) => return (refusal_of_a_check_out(refusal), Vec::new()),
    };
    if let Some(layout_the_latest_write_left) = layout_the_latest_write_left {
        checkout.current_image_layout = layout_the_latest_write_left.0;
    }

    if let Err(refusal) =
        record_check_out_lease_or_refusal(state.check_out_leases(), surface_id, lease_holder)
    {
        return (refusal, Vec::new());
    }

    if !peer_holds_the_pool_slot_import && let Some(pool_slot) = published_pool_slot {
        pool_slot_keys_handed_memory.remember(pool_slot);
    }
    let mut response = surface_share_check_out_metadata(state, surface_id, &checkout);
    let the_process_asking_acquired_it_to_write = state.engine_gpu().and_then(|engine_gpu| {
        engine_gpu.whether_the_process_acquired_the_surface_to_write(surface_id, peer_process_id)
    });
    if let Some(the_process_asking_acquired_it_to_write) = the_process_asking_acquired_it_to_write {
        response[SURFACE_SHARE_THE_PROCESS_ASKING_ACQUIRED_IT_TO_WRITE_FIELD] =
            the_process_asking_acquired_it_to_write.into();
    }
    let reply_handles = if peer_holds_the_pool_slot_import {
        Vec::new()
    } else {
        checkout.into_every_handle(the_process_asking_acquired_it_to_write == Some(true))
    };
    (response, reply_handles)
}

pub(in crate::linux_and_windows_surface_share::surface_share_service) fn handle_release_check_out(
    state: &SurfaceShareState,
    request: &serde_json::Value,
    lease_holder: SurfaceCheckOutLeaseHolderId,
) -> (serde_json::Value, Vec<SurfaceHandleInTheTable>) {
    (
        answer_release_check_out(state.check_out_leases(), request, lease_holder),
        Vec::new(),
    )
}

pub(in crate::linux_and_windows_surface_share::surface_share_service) fn handle_lookup(
    state: &SurfaceShareState,
    request: &serde_json::Value,
) -> (serde_json::Value, Vec<SurfaceHandleInTheTable>) {
    let Some(surface_id) = requested_surface_id(request) else {
        return (
            serde_json::json!({"error": "missing surface_id"}),
            Vec::new(),
        );
    };
    if let Some(refusal) = refusal_of_a_retired_frame_id(state.check_out_leases(), surface_id) {
        return (refusal, Vec::new());
    }
    match state.check_out_one_registration(surface_id, None) {
        Ok(checkout) => (
            surface_share_check_out_metadata(state, surface_id, &checkout),
            checkout.into_every_handle(false),
        ),
        Err(refusal) => (refusal_of_a_check_out(refusal), Vec::new()),
    }
}
