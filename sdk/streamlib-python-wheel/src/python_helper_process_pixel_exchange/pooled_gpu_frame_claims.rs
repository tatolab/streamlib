// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The pooled GPU frames a helper reads and acquires, held against producer
//! reuse by claims in their pools' claim tables rather than a surface-share
//! request per frame.

use std::sync::Arc;

use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use streamlib::sdk::context::GpuPoolSlotFrameDescriptorBody;
use streamlib_surface_client::{
    gpu_pool_uuid_of_its_wire_name, published_frame_id_of_pool_slot,
    split_pool_slot_and_frame_generation,
};

use super::HelperProcessGpuExchangeClient;
use super::parent_and_surface_share_round_trips::optional_decimal_string_field;
use streamlib_gpu_frame_import_client::{
    BeatOfTheMessageThatBroughtAFrame, GpuPoolSlotFrameClaimOfThisImporter,
};

/// The pool-slot descriptor a parent's answer to an acquire carries, `None`
/// where it carries none, as an acquire from no pool answers.
pub(crate) fn pooled_frame_an_acquire_answered<'py>(
    acquire_response: &Bound<'py, PyAny>,
) -> Option<Bound<'py, PyAny>> {
    acquire_response
        .get_item("gpu_pool_slot_frame")
        .ok()
        .filter(|pooled_frame| !pooled_frame.is_none())
}

impl HelperProcessGpuExchangeClient {
    /// Claim the frame `surface_id` names in its pool's claim table, with no
    /// surface-share request; `None` for a frame no table this helper holds
    /// covers, which a checkout holds instead.
    pub(crate) fn claim_in_its_pool_claim_table(
        &self,
        surface_id: &str,
    ) -> PyResult<Option<Arc<GpuPoolSlotFrameClaimOfThisImporter>>> {
        self.claim_in_its_pool_claim_table_refusing_by_message(surface_id)
            .map_err(PyRuntimeError::new_err)
    }

    /// [`Self::claim_in_its_pool_claim_table`], refusing with a message rather
    /// than a Python exception, for a caller holding no interpreter.
    pub(crate) fn claim_in_its_pool_claim_table_refusing_by_message(
        &self,
        surface_id: &str,
    ) -> Result<Option<Arc<GpuPoolSlotFrameClaimOfThisImporter>>, String> {
        self.gpu_pool_claim_tables
            .claim_the_frame_named_refusing_a_recycled_one(surface_id)
            .map_err(String::from)
    }

    /// Claim the frame `surface_id` names in its pool's claim table where this
    /// helper knows it by that name alone, as one a message of a node's own type
    /// names; see
    /// [`GpuPoolClaimTablesOfThisImporter::claim_a_frame_known_by_its_name_alone`](streamlib_gpu_frame_import_client::GpuPoolClaimTablesOfThisImporter::claim_a_frame_known_by_its_name_alone).
    pub(super) fn claim_a_pooled_gpu_frame_known_by_its_name_alone(
        &self,
        surface_id: &str,
    ) -> PyResult<Option<Arc<GpuPoolSlotFrameClaimOfThisImporter>>> {
        self.gpu_pool_claim_tables
            .claim_a_frame_known_by_its_name_alone(surface_id, &self.surface_share_connection)
            .map_err(|refusal| PyRuntimeError::new_err(refusal.into_words()))
    }

    /// The pool, slot and generation of the pooled frame `surface_id` names,
    /// for a frame program to import: one this helper read or acquired, or one
    /// it knows by that name alone, whose pool's claim table is asked for the
    /// first time a frame of it is named.
    pub(crate) fn descriptor_for_an_import_of_the_pooled_gpu_frame_named(
        &self,
        python: Python<'_>,
        surface_id: &str,
    ) -> Option<GpuPoolSlotFrameDescriptorBody> {
        self.descriptor_of_the_pooled_gpu_frame_named(surface_id)
            .or_else(|| {
                python.detach(|| {
                    self.gpu_pool_claim_tables
                        .descriptor_of_a_frame_known_by_its_name_alone(
                            surface_id,
                            &self.surface_share_connection,
                        )
                })
            })
    }

    /// Take in the pooled frame a read carried and claim it, so the slot is
    /// never rehanded while the read's payload is held; see
    /// [`GpuPoolClaimTablesOfThisImporter::note_and_claim_a_pooled_frame`](streamlib_gpu_frame_import_client::GpuPoolClaimTablesOfThisImporter::note_and_claim_a_pooled_frame).
    pub(crate) fn note_and_claim_the_pooled_gpu_frame_a_read_carries(
        &self,
        pooled_frame: GpuPoolSlotFrameDescriptorBody,
    ) -> PyResult<Option<Arc<GpuPoolSlotFrameClaimOfThisImporter>>> {
        self.note_and_claim_the_pooled_gpu_frame_a_read_carries_refusing_by_message(pooled_frame)
            .map_err(PyRuntimeError::new_err)
    }

    /// [`Self::note_and_claim_the_pooled_gpu_frame_a_read_carries`], refusing
    /// with a message rather than a Python exception, for a caller holding no
    /// interpreter.
    pub(crate) fn note_and_claim_the_pooled_gpu_frame_a_read_carries_refusing_by_message(
        &self,
        pooled_frame: GpuPoolSlotFrameDescriptorBody,
    ) -> Result<Option<Arc<GpuPoolSlotFrameClaimOfThisImporter>>, String> {
        self.gpu_pool_claim_tables
            .note_and_claim_a_pooled_frame(pooled_frame, &self.surface_share_connection)
            .map_err(String::from)
    }

    /// Remember that a message written on tick `beat_tick` of the project's
    /// beat, or on none, brought this helper `pooled_frame`.
    pub(crate) fn note_the_message_that_brought_a_pooled_gpu_frame(
        &self,
        pooled_frame: &GpuPoolSlotFrameDescriptorBody,
        beat_tick: Option<i64>,
    ) {
        self.gpu_pool_claim_tables
            .note_the_message_that_brought_a_frame(pooled_frame, beat_tick);
    }

    /// When on the project's beat the message that brought this helper the
    /// frame `published_frame_id` names was written; `None` for a frame no
    /// message brought.
    pub(crate) fn beat_of_the_message_that_brought(
        &self,
        published_frame_id: &str,
    ) -> Option<BeatOfTheMessageThatBroughtAFrame> {
        self.gpu_pool_claim_tables
            .beat_of_the_message_that_brought(published_frame_id)
    }

    /// The number of the message that last brought this helper the frame
    /// `published_frame_id` names; `None` for a frame no message brought.
    pub(crate) fn number_of_the_message_that_brought(
        &self,
        published_frame_id: &str,
    ) -> Option<u64> {
        self.gpu_pool_claim_tables
            .number_of_the_message_that_brought(published_frame_id)
    }

    /// How many times this helper wrote a frame a message brought it.
    pub(crate) fn writes_of_brought_frames(&self) -> u64 {
        self.gpu_pool_claim_tables.writes_of_brought_frames()
    }

    /// Note that this helper has the engine write the frame `surface_id` names
    /// in place, so it no longer holds what a message brought: said where each
    /// such write is asked for. A write of this helper's own mapping says it as
    /// it waits for the frame's reads.
    pub(crate) fn note_the_engine_writes_a_brought_frame(&self, surface_id: &str) {
        self.gpu_pool_claim_tables
            .note_a_brought_frame_is_written_here(surface_id);
    }

    /// Remember `pooled_frame`, the descriptor an acquire from this helper's
    /// own output pool answered, which its writes of the frame carry; an
    /// acquire from no pool answers none.
    pub(crate) fn note_the_pooled_frame_an_acquire_answered(
        &self,
        published_frame_id: &str,
        pooled_frame: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<()> {
        let Some(pooled_frame) = pooled_frame else {
            return Ok(());
        };
        let pool_wire_name: String = pooled_frame.get_item("pool")?.extract()?;
        let pool = gpu_pool_uuid_of_its_wire_name(&pool_wire_name).ok_or_else(|| {
            PyRuntimeError::new_err(format!(
                "the parent's acquire named GPU pool {pool_wire_name:?}, which is not 32 hex \
                 digits"
            ))
        })?;
        let generation_digits: String = pooled_frame.get_item("generation")?.extract()?;
        let generation = generation_digits.parse::<u64>().map_err(|_| {
            PyRuntimeError::new_err(format!(
                "the parent's acquire named frame generation {generation_digits:?}, which is not \
                 a decimal u64"
            ))
        })?;
        self.gpu_pool_claim_tables.note_an_acquired_pooled_frame(
            published_frame_id,
            GpuPoolSlotFrameDescriptorBody {
                pool,
                slot: pooled_frame.get_item("slot")?.extract()?,
                generation,
                timeline_value: 0,
                image_layout: 0,
            },
        );
        Ok(())
    }

    /// Record the layout a kernel run left each texture it bound in, and the
    /// value it signals on the `produce_done` timeline of each it wrote.
    pub(crate) fn note_the_texture_layouts_a_run_left(&self, run_response: &Bound<'_, PyAny>) {
        for (surface_id, layout) in
            surfaces_a_run_response_lists(run_response, "texture_layouts_after_the_run")
        {
            if let Ok(image_layout) = layout
                .get_item("image_layout")
                .and_then(|value| value.extract::<i32>())
            {
                self.gpu_pool_claim_tables
                    .note_the_layout_a_run_left(&surface_id, image_layout);
            }
            self.note_the_timeline_value_a_run_listed(&surface_id, &layout);
        }
    }

    /// Record the value a run signals on the `produce_done` timeline of each
    /// tensor it binds that carries one: on its frame's descriptor for a frame
    /// of a pooled tensor, which this helper publishes for its readers to wait
    /// for, and by surface id for any other tensor, which this helper's own
    /// read-only views wait for.
    pub(crate) fn note_the_tensor_completions_a_run_signals(
        &self,
        run_response: &Bound<'_, PyAny>,
    ) {
        for (surface_id, tensor_completion) in
            surfaces_a_run_response_lists(run_response, "tensor_completions_after_the_run")
        {
            if split_pool_slot_and_frame_generation(&surface_id).is_some() {
                self.note_the_timeline_value_a_run_listed(&surface_id, &tensor_completion);
                continue;
            }
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            if let Ok(Some(timeline_value)) =
                optional_decimal_string_field(&tensor_completion, "timeline_value")
            {
                self.latest_run_completion_of_each_tensor_outside_a_pool
                    .lock()
                    .entry(surface_id)
                    .and_modify(|latest| *latest = (*latest).max(timeline_value))
                    .or_insert(timeline_value);
            }
        }
    }

    /// The latest value this helper's runs signal on the completion timeline
    /// of the tensor `surface_id` names, its frame's descriptor's for a frame
    /// of a pooled tensor; 0 for a tensor no run of this helper bound.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub(crate) fn latest_run_completion_of_the_tensor_named(&self, surface_id: &str) -> u64 {
        if split_pool_slot_and_frame_generation(surface_id).is_some() {
            return self
                .descriptor_of_the_pooled_gpu_frame_named(surface_id)
                .map_or(0, |descriptor| descriptor.timeline_value);
        }
        self.latest_run_completion_of_each_tensor_outside_a_pool
            .lock()
            .get(surface_id)
            .copied()
            .unwrap_or(0)
    }

    /// Record the `timeline_value` an entry `listed` of a run's response
    /// names for the frame `surface_id` names, where it names one.
    fn note_the_timeline_value_a_run_listed(&self, surface_id: &str, listed: &Bound<'_, PyAny>) {
        if let Ok(Some(timeline_value)) = optional_decimal_string_field(listed, "timeline_value") {
            self.gpu_pool_claim_tables
                .note_the_timeline_value_a_run_signals(surface_id, timeline_value);
        }
    }

    /// The descriptor a write of the pooled frame `published_frame_id` names
    /// carries, as this helper last read or acquired it.
    pub(crate) fn descriptor_of_the_pooled_gpu_frame_named(
        &self,
        published_frame_id: &str,
    ) -> Option<GpuPoolSlotFrameDescriptorBody> {
        self.gpu_pool_claim_tables
            .descriptor_of_the_frame_named(published_frame_id)
    }

    /// The id the pooled frame `pooled_frame` is published under, once a read
    /// of it taught this helper its slot's key.
    pub(crate) fn published_frame_id_of_the_pooled_gpu_frame(
        &self,
        pooled_frame: &GpuPoolSlotFrameDescriptorBody,
    ) -> Option<String> {
        self.gpu_pool_claim_tables
            .pool_slot_key_of(pooled_frame)
            .map(|pool_slot_key| {
                published_frame_id_of_pool_slot(&pool_slot_key, pooled_frame.generation)
            })
    }
}

/// Each entry of the list `field` of a run's response, with the surface id it
/// names; an entry naming none, and a response listing nothing, yield nothing.
fn surfaces_a_run_response_lists<'py>(
    run_response: &Bound<'py, PyAny>,
    field: &str,
) -> impl Iterator<Item = (String, Bound<'py, PyAny>)> {
    run_response
        .get_item(field)
        .and_then(|listed| listed.try_iter())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let surface_id = entry
                .get_item("surface_id")
                .and_then(|value| value.extract::<String>())
                .ok()?;
            Some((surface_id, entry))
        })
}
