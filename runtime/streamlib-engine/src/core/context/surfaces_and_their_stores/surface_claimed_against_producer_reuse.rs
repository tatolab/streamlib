// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A native consumer's claim on a published frame: a share of the frame's
//! backing in this process, which its producer's pool counts as a holder.

use crate::core::context::surfaces_and_their_stores::surface_backing_resolution::ResolvedSurfaceBacking;
use crate::core::context::{GpuContext, GpuContextLimitedAccess};
use crate::core::error::{Error, Result};

/// A published frame held against its producer's reuse: while this lives, the
/// pool that published the frame never rehands its slot.
#[must_use = "a claim holds the frame only while it is kept"]
pub struct SurfaceClaimedAgainstProducerReuse {
    same_process_backing_share: Option<ResolvedSurfaceBacking>,
    /// The frame claimed, so a test can count the claims taken on each.
    #[cfg(test)]
    surface_id: String,
}

impl SurfaceClaimedAgainstProducerReuse {
    /// Whether the claim holds a share of the frame's backing, and so keeps
    /// its producer from handing the slot out again; a frame no pool in this
    /// process published has no backing here to share.
    pub(crate) fn holds_a_share_of_the_frame(&self) -> bool {
        self.same_process_backing_share.is_some()
    }
}

/// How many claims this process has taken on a frame, and how many of them
/// it still holds.
#[cfg(test)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ClaimsOfOneFrame {
    pub(crate) taken: usize,
    pub(crate) held: usize,
}

/// The claims this process has taken, by the frame they claim; each test runs
/// in a process of its own.
#[cfg(test)]
static CLAIMS_BY_FRAME_IN_THIS_PROCESS: std::sync::Mutex<
    std::collections::BTreeMap<String, ClaimsOfOneFrame>,
> = std::sync::Mutex::new(std::collections::BTreeMap::new());

#[cfg(test)]
fn claims_by_frame_in_this_process()
-> std::sync::MutexGuard<'static, std::collections::BTreeMap<String, ClaimsOfOneFrame>> {
    CLAIMS_BY_FRAME_IN_THIS_PROCESS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
impl SurfaceClaimedAgainstProducerReuse {
    /// How many claims this process holds.
    pub(crate) fn held_in_this_process() -> usize {
        claims_by_frame_in_this_process()
            .values()
            .map(|claims| claims.held)
            .sum()
    }

    /// The claims this process has taken on the frame `surface_id`, and how
    /// many it still holds.
    pub(crate) fn claims_of_the_frame(surface_id: &str) -> ClaimsOfOneFrame {
        claims_by_frame_in_this_process()
            .get(surface_id)
            .copied()
            .unwrap_or_default()
    }

    fn note_it_is_taken(surface_id: &str) {
        let mut claims_by_frame = claims_by_frame_in_this_process();
        let claims = claims_by_frame.entry(surface_id.to_string()).or_default();
        claims.taken += 1;
        claims.held += 1;
    }
}

#[cfg(test)]
impl Drop for SurfaceClaimedAgainstProducerReuse {
    fn drop(&mut self) {
        if let Some(claims) = claims_by_frame_in_this_process().get_mut(&self.surface_id) {
            claims.held -= 1;
        }
    }
}

impl GpuContext {
    /// Claim a published frame against its producer's reuse.
    ///
    /// The share is taken before the frame's generation is checked, and the
    /// check waits out any hand-off in progress, so a hand-off either sees the
    /// share or retires the id before the check refuses it. The share is the
    /// backing [`Self::same_process_backing_of_surface`] finds, or else the
    /// tensor storage buffer the parent-wide map holds for the frame's slot,
    /// which a node output pool of tensors counts as a holder as it counts a
    /// binding's. A frame no pool in this process published has no backing
    /// here to share, and the claim holds none.
    pub(crate) fn claim_surface_against_producer_reuse(
        &self,
        surface_id: &str,
    ) -> Result<SurfaceClaimedAgainstProducerReuse> {
        let same_process_backing_share = self.same_process_backing_of_surface(surface_id);
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let same_process_backing_share = same_process_backing_share.or_else(|| {
            self.buffer_of_the_slot_in_the_parent_wide_map(surface_id)
                .map(ResolvedSurfaceBacking::StorageBuffer)
        });
        self.refuse_a_retired_frame_id(surface_id)?;
        #[cfg(test)]
        SurfaceClaimedAgainstProducerReuse::note_it_is_taken(surface_id);
        Ok(SurfaceClaimedAgainstProducerReuse {
            same_process_backing_share,
            #[cfg(test)]
            surface_id: surface_id.to_string(),
        })
    }
}

impl GpuContext {
    /// Claims, in this process, the pooled GPU frame a message names against its producer's
    /// reuse, as a native reader of the frame claims it; nothing for a frame of a pool no claim
    /// table in this process names, as one another runtime published.
    pub(crate) fn claim_of_a_pooled_gpu_frame_against_producer_reuse(
        &self,
    ) -> crate::iceoryx2::ClaimOfThePooledGpuFrameAMessageNames {
        let gpu = self.clone();
        Box::new(move |gpu_pool_slot_frame| {
            let Some(claim_table) = gpu.the_claim_table_in_this_process_of(&gpu_pool_slot_frame)
            else {
                return Ok(None);
            };
            published_frame_id_in(&claim_table, &gpu_pool_slot_frame)
                .and_then(|surface_id| gpu.claim_surface_against_producer_reuse(&surface_id))
                .map(|claim| {
                    Some(Box::new(claim) as crate::iceoryx2::PooledGpuFrameClaimAMessageHolds)
                })
                .map_err(|refusal| refusal.to_string())
        })
    }
}

impl GpuContext {
    /// The surface id of the frame `gpu_pool_slot_frame` names, read from its
    /// pool's claim table in this process: the slot's key at the frame's
    /// generation. Refused when no claim table here names the pool, as for a
    /// frame another runtime published, or the table leases the row to no slot.
    pub(crate) fn published_frame_id_of_the_gpu_pool_slot_frame(
        &self,
        gpu_pool_slot_frame: &streamlib_ipc_types::GpuPoolSlotFrameDescriptorBody,
    ) -> Result<String> {
        let claim_table = self
            .the_claim_table_in_this_process_of(gpu_pool_slot_frame)
            .ok_or_else(|| {
                let pool_wire_name =
                    streamlib_surface_client::gpu_pool_uuid_wire_name(&gpu_pool_slot_frame.pool);
                Error::GpuError(format!(
                    "no claim table in this process names GPU pool {pool_wire_name}, so its \
                     frames are not this runtime's"
                ))
            })?;
        published_frame_id_in(&claim_table, gpu_pool_slot_frame)
    }

    /// The surface id of the frame `gpu_pool_slot_frame` names while its slot
    /// still publishes it, the slot's key at the frame's generation, as
    /// [`Self::published_frame_id_of_the_gpu_pool_slot_frame`] reads it, the
    /// generation checked against the one the slot's claim-table row
    /// publishes: refused as retired where the row publishes a later
    /// generation or is retiring a frame no claim holds, and as not published where no
    /// claim table here names the pool, the row is past the table's, leased
    /// to no slot, or publishes an earlier generation.
    pub(crate) fn frame_id_of_a_gpu_pool_slot_frame_still_published(
        &self,
        gpu_pool_slot_frame: &streamlib_ipc_types::GpuPoolSlotFrameDescriptorBody,
    ) -> std::result::Result<String, FrameOfAGpuPoolSlotNotRead> {
        let pool_wire_name =
            streamlib_surface_client::gpu_pool_uuid_wire_name(&gpu_pool_slot_frame.pool);
        let generation = gpu_pool_slot_frame.generation;
        let claim_table = self
            .the_claim_table_in_this_process_of(gpu_pool_slot_frame)
            .ok_or_else(|| {
                FrameOfAGpuPoolSlotNotRead::NotPublished(format!(
                    "no claim table in this process names GPU pool {pool_wire_name}"
                ))
            })?;
        let row = gpu_pool_slot_frame.slot;
        let (published, retiring) = claim_table
            .published_generation_of_the_row(row)
            .ok_or_else(|| {
                FrameOfAGpuPoolSlotNotRead::NotPublished(format!(
                    "GPU pool {pool_wire_name} holds no row {row}"
                ))
            })?;
        // A pool marks a row retiring before it looks for a claim the second time, and takes the
        // mark back when it finds one, so a claimed frame is read through the mark.
        let is_retired = published > generation
            || (published == generation
                && retiring
                && !claim_table.whether_a_claim_holds_the_frame(row, generation));
        if is_retired {
            return Err(FrameOfAGpuPoolSlotNotRead::Retired(format!(
                "row {row} of GPU pool {pool_wire_name} has retired the frame of generation \
                 {generation}: it publishes generation {published}{}",
                if retiring { " and is retiring it" } else { "" }
            )));
        }
        if published < generation {
            return Err(FrameOfAGpuPoolSlotNotRead::NotPublished(format!(
                "row {row} of GPU pool {pool_wire_name} publishes generation {published}, \
                 before the frame of generation {generation}"
            )));
        }
        published_frame_id_in(&claim_table, gpu_pool_slot_frame)
            .map_err(|refusal| FrameOfAGpuPoolSlotNotRead::NotPublished(refusal.to_string()))
    }

    /// The claim table in this process naming the pool of `gpu_pool_slot_frame`; `None` when
    /// this process shares no surface store or no table here names the pool.
    fn the_claim_table_in_this_process_of(
        &self,
        gpu_pool_slot_frame: &streamlib_ipc_types::GpuPoolSlotFrameDescriptorBody,
    ) -> Option<std::sync::Arc<crate::core::context::GpuPoolClaimTable>> {
        self.surface_store()?
            .check_out_leases()?
            .gpu_pool_claim_tables()
            .table_named(&gpu_pool_slot_frame.pool)
    }

    /// Claim, for `column`, the frame the row of `gpu_pool_slot_frame` publishes, and mark the
    /// row retiring over the claim: the row as it stands while its pool, about to hand the slot
    /// out again, has yet to see a claim another process took between its two looks for one.
    /// `false` when no table here names the pool, or the frame is claimable no more.
    #[cfg(test)]
    pub(crate) fn claim_the_frame_a_gpu_pool_slot_row_is_marked_retiring(
        &self,
        gpu_pool_slot_frame: &streamlib_ipc_types::GpuPoolSlotFrameDescriptorBody,
        column: streamlib_ipc_types::GpuPoolClaimantColumn,
    ) -> bool {
        self.with_the_claim_table_row_of(gpu_pool_slot_frame, |row| {
            if row
                .claim_frame(column, gpu_pool_slot_frame.generation)
                .is_err()
            {
                return false;
            }
            // SAFETY: the row is `repr(C)`, and the word at this offset is the atomic it publishes
            // its generation in, which other threads and processes reach only as an atomic.
            let published_generation = unsafe {
                &*std::ptr::from_ref(row)
                    .cast::<u8>()
                    .add(streamlib_ipc_types::GPU_POOL_CLAIM_TABLE_ROW_PUBLISHED_GENERATION_OFFSET)
                    .cast::<std::sync::atomic::AtomicU64>()
            };
            published_generation.fetch_or(
                streamlib_ipc_types::GPU_POOL_CLAIM_TABLE_RETIRING_GENERATION_BIT,
                std::sync::atomic::Ordering::SeqCst,
            );
            true
        })
        .unwrap_or(false)
    }

    /// Retire the frame the row of `gpu_pool_slot_frame` publishes for a
    /// rehand, as its pool does before handing the slot out again, answering
    /// whether it was retired: no claim held it and a table here names it.
    #[cfg(test)]
    pub(crate) fn retire_the_frame_a_gpu_pool_slot_row_publishes(
        &self,
        gpu_pool_slot_frame: &streamlib_ipc_types::GpuPoolSlotFrameDescriptorBody,
    ) -> bool {
        self.with_the_claim_table_row_of(gpu_pool_slot_frame, |row| {
            matches!(
                row.retire_for_a_rehand(row.published_generation()),
                streamlib_ipc_types::GpuPoolSlotRehandTest::RetiredForTheRehand
            )
        })
        .unwrap_or(false)
    }

    /// What `of_the_row` makes of the claim-table row of `gpu_pool_slot_frame`; `None` when no
    /// table here names its pool, or the table holds no such row.
    #[cfg(test)]
    fn with_the_claim_table_row_of<Outcome>(
        &self,
        gpu_pool_slot_frame: &streamlib_ipc_types::GpuPoolSlotFrameDescriptorBody,
        of_the_row: impl FnOnce(&streamlib_ipc_types::GpuPoolClaimTableRow) -> Outcome,
    ) -> Option<Outcome> {
        let claim_table = self.the_claim_table_in_this_process_of(gpu_pool_slot_frame)?;
        claim_table
            .shared_rows()
            .rows()
            .get(gpu_pool_slot_frame.slot as usize)
            .map(of_the_row)
    }
}

/// Why the frame of a GPU pool slot a reader names is not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FrameOfAGpuPoolSlotNotRead {
    /// No claim table here publishes it, or its slot publishes an earlier
    /// frame.
    NotPublished(String),
    /// Its slot has published a later frame since, or is retiring it.
    Retired(String),
}

/// The surface id of the frame `gpu_pool_slot_frame` names in `claim_table`, its pool's:
/// the slot's key at the frame's generation. Refused when the table leases the row to no
/// slot.
fn published_frame_id_in(
    claim_table: &crate::core::context::GpuPoolClaimTable,
    gpu_pool_slot_frame: &streamlib_ipc_types::GpuPoolSlotFrameDescriptorBody,
) -> Result<String> {
    let pool_wire_name =
        streamlib_surface_client::gpu_pool_uuid_wire_name(&gpu_pool_slot_frame.pool);
    let pool_slot_key = claim_table
        .rows_leased_to_slots()
        .into_iter()
        .find(|leased_row| leased_row.row_index == gpu_pool_slot_frame.slot)
        .map(|leased_row| leased_row.pool_slot_key)
        .ok_or_else(|| {
            Error::GpuError(format!(
                "GPU pool {pool_wire_name} leases row {} to no slot, so the frame it named \
                 at generation {} is gone",
                gpu_pool_slot_frame.slot, gpu_pool_slot_frame.generation
            ))
        })?;
    Ok(crate::core::rhi::published_frame_id_of_pool_slot(
        &pool_slot_key,
        gpu_pool_slot_frame.generation,
    ))
}

impl GpuContextLimitedAccess {
    /// Hold a published frame against its producer's reuse until the claim
    /// drops, refusing a frame id its pool has already retired as recycled.
    pub fn claim_surface_against_producer_reuse(
        &self,
        surface_id: &str,
    ) -> Result<SurfaceClaimedAgainstProducerReuse> {
        self.host_inner()
            .claim_surface_against_producer_reuse(surface_id)
    }
}
