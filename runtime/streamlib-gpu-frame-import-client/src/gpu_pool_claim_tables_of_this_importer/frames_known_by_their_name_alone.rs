// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The pooled frames this importer knows by their published id alone: a message
//! of a node's own type names a frame some other node read or wrote, and
//! carries none of the descriptor a pin's message does.
//!
//! Such a frame is held and named to a frame program through its pool's claim
//! table, as a read's is. It is never noted among the frames read or acquired:
//! nothing here knows the layout its producer left it in or the timeline value
//! its write signals, which a CPU or CUDA import of a noted frame relies on.

use std::sync::Arc;

use streamlib_ipc_types::GpuPoolSlotFrameDescriptorBody;
use streamlib_surface_client::{
    SURFACE_SHARE_CLAIM_TABLE_OF_GPU_POOL_OP, split_pool_slot_and_frame_generation,
};

use super::{
    GpuPoolClaimTableHandOverFailure, GpuPoolClaimTablesOfThisImporter, GpuPoolFrameHoldRefusal,
    GpuPoolSlotFrameClaimOfThisImporter, the_refusal_of_a_recycled_frame,
};
use crate::SurfaceShareConnectionOfThisImporter;

impl GpuPoolClaimTablesOfThisImporter {
    /// The pool, claim table row and generation of the frame
    /// `published_frame_id` names, for a frame program to import. The first
    /// frame of a pool this importer holds no table of fetches it over
    /// `surface_share_connection` once. `None` where no claim table covers the
    /// frame.
    pub fn descriptor_of_a_frame_known_by_its_name_alone<
        PoolSlotImport: Clone + Send + Sync + 'static,
    >(
        &self,
        published_frame_id: &str,
        surface_share_connection: &SurfaceShareConnectionOfThisImporter<PoolSlotImport>,
    ) -> Option<GpuPoolSlotFrameDescriptorBody> {
        let (pool_slot_key, generation) = split_pool_slot_and_frame_generation(published_frame_id)?;
        let (pool, slot) = self.pool_and_row_of(pool_slot_key).or_else(|| {
            self.fetch_the_claim_table_covering(
                published_frame_id,
                pool_slot_key,
                surface_share_connection,
            );
            self.pool_and_row_of(pool_slot_key)
        })?;
        Some(GpuPoolSlotFrameDescriptorBody {
            pool,
            slot,
            generation,
            timeline_value: 0,
            image_layout: 0,
        })
    }

    /// Claim the frame `published_frame_id` names in its pool's claim table,
    /// known by that name alone. `None` where no claim table covers it or its
    /// slot has yet to publish it, which a checkout holds instead; refused when
    /// the slot moved past it.
    pub fn claim_a_frame_known_by_its_name_alone<PoolSlotImport: Clone + Send + Sync + 'static>(
        &self,
        published_frame_id: &str,
        surface_share_connection: &SurfaceShareConnectionOfThisImporter<PoolSlotImport>,
    ) -> Result<Option<Arc<GpuPoolSlotFrameClaimOfThisImporter>>, GpuPoolFrameHoldRefusal> {
        let Some(frame) = self.descriptor_of_a_frame_known_by_its_name_alone(
            published_frame_id,
            surface_share_connection,
        ) else {
            return Ok(None);
        };
        let Some(claim_table) = self.claim_tables_by_pool.lock().get(&frame.pool).cloned() else {
            return Ok(None);
        };
        let Some(pool_slot_key) = self.pool_slot_key_of(&frame) else {
            return Ok(None);
        };
        let Some(row) = claim_table.shared_rows.rows().get(frame.slot as usize) else {
            return Ok(None);
        };
        match row.claim_frame(claim_table.claimant_column, frame.generation) {
            Ok(()) => Ok(Some(Arc::new(GpuPoolSlotFrameClaimOfThisImporter {
                claim_table,
                claimed_frame: frame,
                pool_slot_key,
            }))),
            Err(unpublished) if unpublished.published_generation < frame.generation => Ok(None),
            Err(recycled) => Err(the_refusal_of_a_recycled_frame(
                published_frame_id,
                &recycled,
            )),
        }
    }

    /// The pool and claim table row the slot `pool_slot_key` leases, where the
    /// row still carries the lease this importer was handed.
    fn pool_and_row_of(&self, pool_slot_key: &str) -> Option<([u8; 16], u32)> {
        let (pool, row_index, row_lease_number) = self
            .leased_slot_by_pool_and_row
            .lock()
            .iter()
            .find(|(_, leased_slot)| leased_slot.pool_slot_key == pool_slot_key)
            .map(|((pool, row_index), leased_slot)| {
                (*pool, *row_index, leased_slot.row_lease_number)
            })?;
        let claim_table = self.claim_tables_by_pool.lock().get(&pool).cloned()?;
        (claim_table
            .shared_rows
            .rows()
            .get(row_index as usize)?
            .lease_number()
            == row_lease_number)
            .then_some((pool, row_index))
    }

    /// Fetch the claim table covering `published_frame_id`, asked for by the
    /// frame's name. A slot the service refuses is not asked for again; a
    /// request that got no answer is, at the next frame.
    fn fetch_the_claim_table_covering<PoolSlotImport: Clone + Send + Sync + 'static>(
        &self,
        published_frame_id: &str,
        pool_slot_key: &str,
        surface_share_connection: &SurfaceShareConnectionOfThisImporter<PoolSlotImport>,
    ) {
        if self
            .pool_slot_keys_in_no_claim_table
            .lock()
            .contains(pool_slot_key)
        {
            return;
        }
        let fetched = self.fetch_the_claim_table_a_request_names(
            &serde_json::json!({
                "op": SURFACE_SHARE_CLAIM_TABLE_OF_GPU_POOL_OP,
                "surface_id": published_frame_id,
            }),
            &format!("the pool of frame {published_frame_id:?}"),
            surface_share_connection,
        );
        match fetched {
            Ok(()) => {}
            Err(GpuPoolClaimTableHandOverFailure::Refused(refusal)) => {
                tracing::debug!("{refusal}; its slot's frames are held through checkouts");
                self.pool_slot_keys_in_no_claim_table
                    .lock()
                    .insert(pool_slot_key.to_string());
            }
            Err(
                GpuPoolClaimTableHandOverFailure::RequestFailed(failure)
                | GpuPoolClaimTableHandOverFailure::AdoptionFailed(failure),
            ) => {
                tracing::warn!(
                    "the claim table covering frame {published_frame_id:?} did not arrive \
                     ({failure}); the next frame asks again"
                );
            }
        }
    }
}
