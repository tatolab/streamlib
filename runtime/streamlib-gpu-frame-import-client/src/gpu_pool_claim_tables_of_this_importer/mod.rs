// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The claim tables this importer was handed, one per GPU pool, and the claims
//! its frames take in them: a pooled frame is held against producer reuse in
//! shared memory, with no surface-share request per frame.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use parking_lot::Mutex;
use streamlib_ipc_types::{
    GpuPoolClaimTableSharedRows, GpuPoolClaimantColumn, GpuPoolFrameRecycled,
    GpuPoolSlotFrameDescriptorBody,
};
use streamlib_surface_client::{
    GpuPoolClaimTableHandOver, SURFACE_SHARE_CLAIM_TABLE_OF_GPU_POOL_OP,
    SURFACE_SHARE_GPU_POOL_FIELD, gpu_pool_uuid_of_its_wire_name, gpu_pool_uuid_wire_name,
    published_frame_id_of_pool_slot, refusal_the_surface_share_service_answered,
    split_pool_slot_and_frame_generation,
};

use crate::messages_that_brought_frames::{
    BeatOfTheMessageThatBroughtAFrame, LatestTicksAFrameOfAPoolWasWrittenOn,
    MessageThatBroughtAFrame,
};
use crate::{SurfaceShareConnectionOfThisImporter, SurfaceShareTransferredHandle};

mod frames_known_by_their_name_alone;

/// Live claims kept before the dead entries are swept.
const LIVE_CLAIMS_HELD_BEFORE_A_SWEEP: usize = 256;

/// One pool's claim table, mapped into this importer, and the column this
/// importer's process claims in.
pub struct GpuPoolClaimTableOfThisImporter {
    shared_rows: GpuPoolClaimTableSharedRows,
    claimant_column: GpuPoolClaimantColumn,
}

/// One frame this importer claimed in its pool's table; dropping it lets go of
/// the claim. Whatever reads the frame's slot holds this until its own GPU
/// reads have completed.
pub struct GpuPoolSlotFrameClaimOfThisImporter {
    claim_table: Arc<GpuPoolClaimTableOfThisImporter>,
    claimed_frame: GpuPoolSlotFrameDescriptorBody,
    pool_slot_key: String,
}

impl GpuPoolSlotFrameClaimOfThisImporter {
    /// The descriptor the frame was claimed by.
    pub fn claimed_frame(&self) -> &GpuPoolSlotFrameDescriptorBody {
        &self.claimed_frame
    }

    /// The key of the pool slot the frame was claimed over.
    pub fn pool_slot_key(&self) -> &str {
        &self.pool_slot_key
    }
}

impl Drop for GpuPoolSlotFrameClaimOfThisImporter {
    fn drop(&mut self) {
        if let Some(row) = self
            .claim_table
            .shared_rows
            .rows()
            .get(self.claimed_frame.slot as usize)
        {
            row.release_frame_claim(self.claim_table.claimant_column);
        }
    }
}

/// Why a pool's claim table hand-over did not land: a request that never got
/// an answer, or a table this process could not map, is asked again on the
/// next frame; an answered refusal is final.
enum GpuPoolClaimTableHandOverFailure {
    RequestFailed(String),
    AdoptionFailed(String),
    Refused(String),
}

/// What a claim of a published frame id came to.
pub enum GpuPoolFrameClaimAttemptOfThisImporter {
    /// The frame is claimed until the claim drops.
    Claimed(Arc<GpuPoolSlotFrameClaimOfThisImporter>),
    /// The slot no longer publishes the frame.
    Recycled(GpuPoolFrameRecycled),
    /// No claim table this importer holds covers the frame; it is held through
    /// a checkout lease instead.
    NotInAClaimTable,
}

/// Why a pooled frame could not be claimed or held, in words a viewer shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GpuPoolFrameHoldRefusal {
    /// The frame's slot moved past it before it was held: its node wrote a
    /// newer frame, or is handing the slot out again and writes its next frame
    /// into another, so a newer frame is the one to read.
    Recycled(String),
    /// Any other refusal.
    Refused(String),
}

impl GpuPoolFrameHoldRefusal {
    /// The refusal's words.
    pub fn words(&self) -> &str {
        match self {
            Self::Recycled(words) | Self::Refused(words) => words,
        }
    }

    /// The refusal's words, taken out of it.
    pub fn into_words(self) -> String {
        match self {
            Self::Recycled(words) | Self::Refused(words) => words,
        }
    }
}

impl fmt::Display for GpuPoolFrameHoldRefusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.words())
    }
}

impl std::error::Error for GpuPoolFrameHoldRefusal {}

impl From<GpuPoolFrameHoldRefusal> for String {
    fn from(refusal: GpuPoolFrameHoldRefusal) -> Self {
        refusal.into_words()
    }
}

/// The refusal of `published_frame_id`, whose slot moved past it as `recycled`
/// says.
fn the_refusal_of_a_recycled_frame(
    published_frame_id: &str,
    recycled: &GpuPoolFrameRecycled,
) -> GpuPoolFrameHoldRefusal {
    GpuPoolFrameHoldRefusal::Recycled(format!(
        "frame {published_frame_id:?} was recycled: its slot publishes generation {}{}, and a \
         published frame is never answered with newer pixels",
        recycled.published_generation,
        if recycled.slot_was_retiring {
            " and is being handed out again"
        } else {
            ""
        }
    ))
}

/// The slot a claim table row was leased to when this importer was handed
/// the table, under the lease that row carried.
struct PoolSlotLeasedARow {
    pool_slot_key: String,
    row_lease_number: u64,
}

/// This importer's claim tables, the pool slot each of their rows is leased to,
/// and the newest frame of each slot this importer read or acquired.
#[derive(Default)]
pub struct GpuPoolClaimTablesOfThisImporter {
    claim_tables_by_pool: Mutex<HashMap<[u8; 16], Arc<GpuPoolClaimTableOfThisImporter>>>,
    pools_whose_claim_table_was_refused: Mutex<HashSet<[u8; 16]>>,
    /// The pool slots no claim table covers, asked for by their key.
    pool_slot_keys_in_no_claim_table: Mutex<HashSet<String>>,
    leased_slot_by_pool_and_row: Mutex<HashMap<([u8; 16], u32), PoolSlotLeasedARow>>,
    newest_frame_by_pool_slot_key: Mutex<HashMap<String, GpuPoolSlotFrameDescriptorBody>>,
    message_that_brought_a_frame_by_pool_slot_key: Mutex<HashMap<String, MessageThatBroughtAFrame>>,
    messages_that_brought_a_frame: AtomicU64,
    writes_of_brought_frames: AtomicU64,
    /// The ticks each pool's frames were last seen to be written on.
    latest_ticks_a_frame_was_written_on_by_pool:
        Mutex<HashMap<[u8; 16], LatestTicksAFrameOfAPoolWasWrittenOn>>,
    live_claims_by_published_frame_id:
        Mutex<HashMap<String, Weak<GpuPoolSlotFrameClaimOfThisImporter>>>,
}

impl GpuPoolClaimTablesOfThisImporter {
    /// Remember that the service refused `pool`'s claim table, so its frames
    /// are read through checkouts without asking again.
    pub fn note_a_refused_hand_over(&self, pool: [u8; 16]) {
        self.pools_whose_claim_table_was_refused.lock().insert(pool);
    }

    /// Whether the service refused `pool`'s claim table to this importer.
    pub fn the_hand_over_was_refused(&self, pool: &[u8; 16]) -> bool {
        self.pools_whose_claim_table_was_refused
            .lock()
            .contains(pool)
    }

    /// Whether this importer holds `frame`'s pool table and knows the slot its
    /// row is leased to now: a row the engine leased again since the hand-over
    /// carries a newer lease number, and its slot is unknown until the next.
    pub fn knows_the_slot_of(&self, frame: &GpuPoolSlotFrameDescriptorBody) -> bool {
        let Some(claim_table) = self.claim_tables_by_pool.lock().get(&frame.pool).cloned() else {
            return false;
        };
        let Some(row) = claim_table.shared_rows.rows().get(frame.slot as usize) else {
            return false;
        };
        self.leased_slot_by_pool_and_row
            .lock()
            .get(&(frame.pool, frame.slot))
            .is_some_and(|leased_slot| leased_slot.row_lease_number == row.lease_number())
    }

    /// Take in a `claim_table_of_gpu_pool` reply: map the table the first
    /// time, and replace what this importer knew of the pool's rows.
    pub fn adopt_a_hand_over(
        &self,
        pool: [u8; 16],
        claim_table_shared_rows_handle: SurfaceShareTransferredHandle,
        hand_over: GpuPoolClaimTableHandOver,
    ) -> Result<(), String> {
        let claimant_column = GpuPoolClaimantColumn::at(hand_over.claimant_column_index)
            .ok_or_else(|| {
                format!(
                    "the claim table hand-over names claimant column {}, past the table's last",
                    hand_over.claimant_column_index
                )
            })?;
        if let std::collections::hash_map::Entry::Vacant(unmapped_pool) =
            self.claim_tables_by_pool.lock().entry(pool)
        {
            let shared_rows = GpuPoolClaimTableSharedRows::adopt(claim_table_shared_rows_handle)
                .map_err(|adoption_failure| adoption_failure.to_string())?;
            unmapped_pool.insert(Arc::new(GpuPoolClaimTableOfThisImporter {
                shared_rows,
                claimant_column,
            }));
        }
        let mut leased_slot_by_pool_and_row = self.leased_slot_by_pool_and_row.lock();
        leased_slot_by_pool_and_row.retain(|(row_pool, _), _| *row_pool != pool);
        for leased_row in hand_over.rows_leased_to_slots {
            leased_slot_by_pool_and_row.insert(
                (pool, leased_row.row_index),
                PoolSlotLeasedARow {
                    pool_slot_key: leased_row.pool_slot_key,
                    row_lease_number: leased_row.row_lease_number,
                },
            );
        }
        Ok(())
    }

    /// Remember `frame` as the newest of its slot unless a newer one is
    /// known, answering the slot's key; `None` when this importer does not know
    /// the slot its row is leased to.
    pub fn note_a_pooled_frame(&self, frame: GpuPoolSlotFrameDescriptorBody) -> Option<String> {
        let pool_slot_key = self.pool_slot_key_of(&frame)?;
        self.newest_frame_by_pool_slot_key
            .lock()
            .entry(pool_slot_key.clone())
            .and_modify(|newest| {
                if frame.generation > newest.generation {
                    *newest = frame;
                }
            })
            .or_insert(frame);
        Some(pool_slot_key)
    }

    /// The key of the slot `frame`'s claim table row is leased to, when this
    /// importer knows it.
    pub fn pool_slot_key_of(&self, frame: &GpuPoolSlotFrameDescriptorBody) -> Option<String> {
        self.leased_slot_by_pool_and_row
            .lock()
            .get(&(frame.pool, frame.slot))
            .map(|leased_slot| leased_slot.pool_slot_key.clone())
    }

    /// Remember `frame` as the newest of the slot `published_frame_id` names:
    /// a frame this importer acquired from its own output pool. The frame
    /// noted again keeps the layout and completion value a run recorded on
    /// it since.
    pub fn note_an_acquired_pooled_frame(
        &self,
        published_frame_id: &str,
        frame: GpuPoolSlotFrameDescriptorBody,
    ) {
        let Some((pool_slot_key, _)) = split_pool_slot_and_frame_generation(published_frame_id)
        else {
            return;
        };
        let mut newest_frame_by_pool_slot_key = self.newest_frame_by_pool_slot_key.lock();
        let already_noted = newest_frame_by_pool_slot_key
            .get(pool_slot_key)
            .is_some_and(|noted| {
                (noted.pool, noted.slot, noted.generation)
                    == (frame.pool, frame.slot, frame.generation)
            });
        if !already_noted {
            newest_frame_by_pool_slot_key.insert(pool_slot_key.to_string(), frame);
        }
    }

    /// The descriptor of the frame `published_frame_id` names, as this importer
    /// last knew it; `None` when it knows no newer or other frame of the slot.
    pub fn descriptor_of_the_frame_named(
        &self,
        published_frame_id: &str,
    ) -> Option<GpuPoolSlotFrameDescriptorBody> {
        let (pool_slot_key, generation) = split_pool_slot_and_frame_generation(published_frame_id)?;
        self.newest_frame_by_pool_slot_key
            .lock()
            .get(pool_slot_key)
            .filter(|frame| frame.generation == generation)
            .copied()
    }

    /// Remember that a message written on tick `beat_tick` of the project's
    /// beat, or on none, brought this importer `frame`; nothing for a frame
    /// whose slot this importer does not know.
    pub fn note_the_message_that_brought_a_frame(
        &self,
        frame: &GpuPoolSlotFrameDescriptorBody,
        beat_tick: Option<i64>,
    ) {
        if let Some(pool_slot_key) = self.pool_slot_key_of(frame) {
            let written = BeatOfTheMessageThatBroughtAFrame {
                tick: beat_tick,
                follows_the_tick_before: beat_tick.is_some_and(|tick| {
                    let mut ticks_by_pool = self.latest_ticks_a_frame_was_written_on_by_pool.lock();
                    let latest_ticks = ticks_by_pool.entry(frame.pool).or_default();
                    latest_ticks.note(tick);
                    latest_ticks.hold_the_tick_before(tick)
                }),
            };
            self.message_that_brought_a_frame_by_pool_slot_key
                .lock()
                .insert(
                    pool_slot_key,
                    MessageThatBroughtAFrame {
                        generation: frame.generation,
                        written,
                        number: Some(
                            self.messages_that_brought_a_frame
                                .fetch_add(1, Ordering::Relaxed)
                                + 1,
                        ),
                    },
                );
        }
    }

    /// When on the project's beat the message that brought this importer the
    /// frame `published_frame_id` names was written; `None` for a frame no
    /// message brought it, as one it acquired itself.
    pub fn beat_of_the_message_that_brought(
        &self,
        published_frame_id: &str,
    ) -> Option<BeatOfTheMessageThatBroughtAFrame> {
        self.of_the_message_that_brought(published_frame_id, |message| message.written)
    }

    /// The number of the message that last brought this importer the frame
    /// `published_frame_id` names, among those that brought it any, from 1: a
    /// frame its producer wrote again in place and sent again has another.
    /// `None` for a frame no message brought it, or that it wrote itself since.
    pub fn number_of_the_message_that_brought(&self, published_frame_id: &str) -> Option<u64> {
        self.of_the_message_that_brought(published_frame_id, |message| message.number)
            .flatten()
    }

    /// Note that this importer writes the frame `published_frame_id` names in
    /// place, so it no longer holds what a message brought.
    pub fn note_a_brought_frame_is_written_here(&self, published_frame_id: &str) {
        let Some((pool_slot_key, generation)) =
            split_pool_slot_and_frame_generation(published_frame_id)
        else {
            return;
        };
        let mut messages = self.message_that_brought_a_frame_by_pool_slot_key.lock();
        let Some(message) = messages.get_mut(pool_slot_key) else {
            return;
        };
        self.writes_of_brought_frames
            .fetch_add(1, Ordering::Relaxed);
        if message.generation == generation {
            message.number = None;
        }
    }

    /// How many times this importer wrote a frame of a slot a message brought
    /// it a frame of, an earlier frame of the slot included.
    pub fn writes_of_brought_frames(&self) -> u64 {
        self.writes_of_brought_frames.load(Ordering::Relaxed)
    }

    fn of_the_message_that_brought<Read>(
        &self,
        published_frame_id: &str,
        read: impl FnOnce(&MessageThatBroughtAFrame) -> Read,
    ) -> Option<Read> {
        let (pool_slot_key, generation) = split_pool_slot_and_frame_generation(published_frame_id)?;
        self.message_that_brought_a_frame_by_pool_slot_key
            .lock()
            .get(pool_slot_key)
            .filter(|message| message.generation == generation)
            .map(read)
    }

    /// Record the layout a run left the frame `published_frame_id` names in.
    pub fn note_the_layout_a_run_left(&self, published_frame_id: &str, image_layout: i32) {
        let Some((pool_slot_key, generation)) =
            split_pool_slot_and_frame_generation(published_frame_id)
        else {
            return;
        };
        if let Some(frame) = self
            .newest_frame_by_pool_slot_key
            .lock()
            .get_mut(pool_slot_key)
            .filter(|frame| frame.generation == generation)
        {
            frame.image_layout = image_layout;
        }
    }

    /// Record the value the run that wrote the frame `published_frame_id`
    /// names signals on its slot's `produce_done` timeline once that write is
    /// done, which a reader on another device waits for before it reads. The
    /// largest value noted stands, however the replies of runs on several
    /// threads are noted.
    pub fn note_the_timeline_value_a_run_signals(
        &self,
        published_frame_id: &str,
        timeline_value: u64,
    ) {
        let Some((pool_slot_key, generation)) =
            split_pool_slot_and_frame_generation(published_frame_id)
        else {
            return;
        };
        if let Some(frame) = self
            .newest_frame_by_pool_slot_key
            .lock()
            .get_mut(pool_slot_key)
            .filter(|frame| frame.generation == generation)
        {
            frame.timeline_value = frame.timeline_value.max(timeline_value);
        }
    }

    /// The claim this importer still holds on `published_frame_id`, if any.
    pub fn live_claim_of(
        &self,
        published_frame_id: &str,
    ) -> Option<Arc<GpuPoolSlotFrameClaimOfThisImporter>> {
        self.live_claims_by_published_frame_id
            .lock()
            .get(published_frame_id)
            .and_then(Weak::upgrade)
    }

    /// Claim the frame `published_frame_id` names in its pool's table — the
    /// claim this importer already holds on it, or a fresh one.
    pub fn claim_the_frame_named(
        &self,
        published_frame_id: &str,
    ) -> GpuPoolFrameClaimAttemptOfThisImporter {
        if let Some(live_claim) = self.live_claim_of(published_frame_id) {
            return GpuPoolFrameClaimAttemptOfThisImporter::Claimed(live_claim);
        }
        let Some(frame) = self.descriptor_of_the_frame_named(published_frame_id) else {
            return GpuPoolFrameClaimAttemptOfThisImporter::NotInAClaimTable;
        };
        let Some(claim_table) = self.claim_tables_by_pool.lock().get(&frame.pool).cloned() else {
            return GpuPoolFrameClaimAttemptOfThisImporter::NotInAClaimTable;
        };
        let Some(row) = claim_table.shared_rows.rows().get(frame.slot as usize) else {
            return GpuPoolFrameClaimAttemptOfThisImporter::NotInAClaimTable;
        };
        if let Err(recycled) = row.claim_frame(claim_table.claimant_column, frame.generation) {
            return GpuPoolFrameClaimAttemptOfThisImporter::Recycled(recycled);
        }
        let Some((pool_slot_key, _)) = split_pool_slot_and_frame_generation(published_frame_id)
        else {
            return GpuPoolFrameClaimAttemptOfThisImporter::NotInAClaimTable;
        };
        let claim = Arc::new(GpuPoolSlotFrameClaimOfThisImporter {
            claim_table,
            claimed_frame: frame,
            pool_slot_key: pool_slot_key.to_string(),
        });
        let mut live_claims = self.live_claims_by_published_frame_id.lock();
        if live_claims.len() >= LIVE_CLAIMS_HELD_BEFORE_A_SWEEP {
            live_claims.retain(|_, claim| claim.strong_count() > 0);
        }
        live_claims.insert(published_frame_id.to_string(), Arc::downgrade(&claim));
        GpuPoolFrameClaimAttemptOfThisImporter::Claimed(claim)
    }

    /// The generation of the newest frame this importer took in over the slot
    /// `published_frame_id` names, when it is newer than the one it names.
    fn newer_generation_taken_in_than(&self, published_frame_id: &str) -> Option<u64> {
        let (pool_slot_key, generation) = split_pool_slot_and_frame_generation(published_frame_id)?;
        self.newest_frame_by_pool_slot_key
            .lock()
            .get(pool_slot_key)
            .map(|newest| newest.generation)
            .filter(|newest| *newest > generation)
    }

    /// Claim the frame `published_frame_id` names in its pool's table;
    /// `None` for a frame no table this importer holds covers, which a
    /// checkout holds instead, and refused when the slot moved past it,
    /// as when this importer already took in a newer frame of the slot.
    pub fn claim_the_frame_named_refusing_a_recycled_one(
        &self,
        published_frame_id: &str,
    ) -> Result<Option<Arc<GpuPoolSlotFrameClaimOfThisImporter>>, GpuPoolFrameHoldRefusal> {
        match self.claim_the_frame_named(published_frame_id) {
            GpuPoolFrameClaimAttemptOfThisImporter::Claimed(claimed) => Ok(Some(claimed)),
            GpuPoolFrameClaimAttemptOfThisImporter::NotInAClaimTable => {
                match self.newer_generation_taken_in_than(published_frame_id) {
                    Some(newer) => Err(GpuPoolFrameHoldRefusal::Recycled(format!(
                        "frame {published_frame_id:?} was recycled: its slot already published \
                         generation {newer}, and a published frame is never answered with \
                         newer pixels"
                    ))),
                    None => Ok(None),
                }
            }
            GpuPoolFrameClaimAttemptOfThisImporter::Recycled(recycled) => Err(
                the_refusal_of_a_recycled_frame(published_frame_id, &recycled),
            ),
        }
    }

    /// Take in a pooled frame a read carried and claim it, so its slot is
    /// never rehanded while the frame is held: the first frame of a pool, or
    /// of a slot this importer does not know yet, fetches the pool's claim
    /// table and its slot keys over `surface_share_connection` once. A pool
    /// whose table the service refuses, such as one past its last claimant
    /// column, is read through checkouts, and answers no claim.
    pub fn note_and_claim_a_pooled_frame<PoolSlotImport: Clone + Send + Sync + 'static>(
        &self,
        pooled_frame: GpuPoolSlotFrameDescriptorBody,
        surface_share_connection: &SurfaceShareConnectionOfThisImporter<PoolSlotImport>,
    ) -> Result<Option<Arc<GpuPoolSlotFrameClaimOfThisImporter>>, GpuPoolFrameHoldRefusal> {
        if self.the_hand_over_was_refused(&pooled_frame.pool) {
            return Ok(None);
        }
        if !self.knows_the_slot_of(&pooled_frame) {
            match self
                .fetch_the_claim_table_of_gpu_pool(pooled_frame.pool, surface_share_connection)
            {
                Ok(()) => {}
                Err(GpuPoolClaimTableHandOverFailure::RequestFailed(request_failure)) => {
                    tracing::warn!(
                        "GPU pool {}: the claim table request failed ({request_failure}); this \
                         frame is read through a checkout and the next frame asks again",
                        gpu_pool_uuid_wire_name(&pooled_frame.pool)
                    );
                    return Ok(None);
                }
                Err(GpuPoolClaimTableHandOverFailure::AdoptionFailed(adoption_failure)) => {
                    tracing::warn!(
                        "GPU pool {}: this importer could not take in the claim table the \
                         service handed over ({adoption_failure}); this frame is read through a \
                         checkout and the next frame asks again",
                        gpu_pool_uuid_wire_name(&pooled_frame.pool)
                    );
                    return Ok(None);
                }
                Err(GpuPoolClaimTableHandOverFailure::Refused(refusal)) => {
                    tracing::warn!(
                        "GPU pool {}: {refusal}; this importer reads the pool's frames through \
                         checkouts",
                        gpu_pool_uuid_wire_name(&pooled_frame.pool)
                    );
                    self.note_a_refused_hand_over(pooled_frame.pool);
                    return Ok(None);
                }
            }
        }
        let Some(pool_slot_key) = self.note_a_pooled_frame(pooled_frame) else {
            return Err(GpuPoolFrameHoldRefusal::Refused(format!(
                "a frame of GPU pool {} names claim table row {}, which the pool's claim table \
                 hand-over leases to no slot",
                gpu_pool_uuid_wire_name(&pooled_frame.pool),
                pooled_frame.slot
            )));
        };
        self.claim_the_frame_named_refusing_a_recycled_one(&published_frame_id_of_pool_slot(
            &pool_slot_key,
            pooled_frame.generation,
        ))
    }

    fn fetch_the_claim_table_of_gpu_pool<PoolSlotImport: Clone + Send + Sync + 'static>(
        &self,
        pool: [u8; 16],
        surface_share_connection: &SurfaceShareConnectionOfThisImporter<PoolSlotImport>,
    ) -> Result<(), GpuPoolClaimTableHandOverFailure> {
        let pool_wire_name = gpu_pool_uuid_wire_name(&pool);
        self.fetch_the_claim_table_a_request_names(
            &serde_json::json!({
                "op": SURFACE_SHARE_CLAIM_TABLE_OF_GPU_POOL_OP,
                SURFACE_SHARE_GPU_POOL_FIELD: pool_wire_name,
            }),
            &format!("GPU pool {pool_wire_name}"),
            surface_share_connection,
        )
    }

    /// Send `request`, a `claim_table_of_gpu_pool`, and take in the table of
    /// the pool the reply names; `whose` says in a refusal what it was asked of.
    fn fetch_the_claim_table_a_request_names<PoolSlotImport: Clone + Send + Sync + 'static>(
        &self,
        request: &serde_json::Value,
        whose: &str,
        surface_share_connection: &SurfaceShareConnectionOfThisImporter<PoolSlotImport>,
    ) -> Result<(), GpuPoolClaimTableHandOverFailure> {
        let (reply, received_handles) = surface_share_connection
            .request(request)
            .map_err(GpuPoolClaimTableHandOverFailure::RequestFailed)?;
        if let Some(refusal) = refusal_the_surface_share_service_answered(&reply) {
            return Err(GpuPoolClaimTableHandOverFailure::Refused(format!(
                "the surface-share service refused the claim table of {whose}: {refusal}"
            )));
        }
        let pool = reply
            .get(SURFACE_SHARE_GPU_POOL_FIELD)
            .and_then(|value| value.as_str())
            .and_then(gpu_pool_uuid_of_its_wire_name)
            .ok_or_else(|| {
                GpuPoolClaimTableHandOverFailure::Refused(format!(
                    "the claim table hand-over of {whose} named no pool"
                ))
            })?;
        let claim_table_shared_rows_handle =
            received_handles.into_iter().next().ok_or_else(|| {
                GpuPoolClaimTableHandOverFailure::Refused(format!(
                    "the claim table hand-over of {whose} carried no handle to the table's memory"
                ))
            })?;
        let hand_over = GpuPoolClaimTableHandOver::from_reply(&reply)
            .map_err(GpuPoolClaimTableHandOverFailure::Refused)?;
        self.adopt_a_hand_over(pool, claim_table_shared_rows_handle, hand_over)
            .map_err(GpuPoolClaimTableHandOverFailure::AdoptionFailed)
    }
}

#[cfg(test)]
mod tests;
