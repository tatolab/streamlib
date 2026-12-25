// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A helper's round trips for its retained frame programs: each declaration
//! over the bridge's socket, the shared-memory channel every frame's delta
//! travels after it, opened once per helper by the names the first reply
//! carries, and the published id of each frame a tick exports.

use std::sync::Arc;

use pyo3::prelude::*;
use pyo3::types::PyDict;
use streamlib::sdk::context::GpuPoolSlotFrameDescriptorBody;
use streamlib::sdk::iceoryx2::{FrameProgramChannelServiceNames, Iceoryx2Node};
use streamlib_surface_client::published_frame_id_of_pool_slot;

use super::{EngineThreadRunningABatch, HelperProcessGpuExchangeClient};
use crate::helper_process_frame_program_channel::HelperProcessFrameProgramChannel;

impl HelperProcessGpuExchangeClient {
    /// Open this helper's frame program channel on `node` from here on: the
    /// iceoryx2 node its data plane opened.
    pub(crate) fn note_the_iceoryx2_node_of_this_helper(&self, node: Iceoryx2Node) {
        let _ = self.iceoryx2_node_of_this_helper.set(node);
    }

    /// The frame program this node keeps under each name.
    pub(crate) fn frame_programs_of_this_node(
        &self,
    ) -> &parking_lot::Mutex<
        std::collections::HashMap<String, Py<crate::python_node_context::PythonFrameProgram>>,
    > {
        &self.frame_programs_of_this_node
    }

    /// Send `op`, a `declare_frame_program` naming a program, and answer the
    /// parent's reply; its refusal, or a failed round trip, is the bridge's
    /// own raise.
    pub(crate) fn declare_a_retained_frame_program<'py>(
        &self,
        python: Python<'py>,
        op: &Bound<'py, PyDict>,
    ) -> PyResult<Bound<'py, PyAny>> {
        self.escalate_request_to_parent.bind(python).call1((op,))
    }

    /// The channel named `service_names`, opened on this helper's iceoryx2
    /// node the first time one is named and kept for every later frame of
    /// every program: the engine opens a helper one channel, and the delta
    /// service holds one publisher. A thread asking while another opens it
    /// waits with the GIL let go, and is answered the channel the other
    /// opened. Refused for a helper with no iceoryx2 node, for a channel that
    /// will not open, and for names other than the ones opened.
    pub(crate) fn frame_program_channel_named(
        &self,
        python: Python<'_>,
        service_names: FrameProgramChannelServiceNames,
    ) -> Result<Arc<HelperProcessFrameProgramChannel>, String> {
        python.detach(|| {
            let mut opened = self.frame_program_channel.lock();
            if let Some(channel) = opened.as_ref() {
                if *channel.service_names() != service_names {
                    return Err(format!(
                        "this helper's frame program channel is open on '{}', and the engine \
                         named '{}'",
                        channel.service_names().delta,
                        service_names.delta
                    ));
                }
                return Ok(Arc::clone(channel));
            }
            let Some(node) = self.iceoryx2_node_of_this_helper.get() else {
                return Err(
                    "this helper opened no iceoryx2 node, so it cannot open the shared-memory \
                     channel its frame programs' deltas travel"
                        .to_string(),
                );
            };
            let channel = Arc::new(HelperProcessFrameProgramChannel::opened_on(
                node,
                service_names,
            )?);
            *opened = Some(Arc::clone(&channel));
            Ok(channel)
        })
    }

    /// Note what a tick's answer names, for a CPU write of a pixel buffer to
    /// wait on: the ticks through `latest_completed_batch`, one that read a
    /// pixel buffer, read none any more, and the tick's own `batch_number` reads
    /// each of `pixel_buffers`.
    pub(crate) fn note_the_pixel_buffers_a_tick_reads_after_its_answer(
        &self,
        batch_number: u64,
        latest_completed_batch: Option<u64>,
        pixel_buffers: Vec<String>,
    ) {
        self.pixel_buffer_reads_of_this_helpers_lists
            .note_an_answer(
                EngineThreadRunningABatch::FrameProgramWorker,
                Some(batch_number),
                latest_completed_batch,
                pixel_buffers,
            );
    }

    /// Note that a tick the engine never answered, or refused once it may have
    /// submitted it, named each of `surface_ids`: the next CPU write of one that
    /// is a pixel buffer waits for the copies the engine may have started.
    pub(crate) fn note_the_surfaces_of_a_tick_no_answer_named_the_reads_of(
        &self,
        surface_ids: Vec<String>,
    ) {
        self.pixel_buffer_reads_of_this_helpers_lists
            .note_a_run_no_answer_named_the_reads_of(
                EngineThreadRunningABatch::FrameProgramWorker,
                surface_ids,
            );
    }

    /// How many pixel buffers this helper keeps with the batch reading each.
    #[cfg(test)]
    pub(crate) fn pixel_buffers_kept_with_their_batch(&self) -> usize {
        self.pixel_buffer_reads_of_this_helpers_lists
            .pixel_buffers_kept()
    }

    /// Adopt the hand-over of `claim_table`, the claim table of `pool`,
    /// as the surface-share service hands one over.
    #[cfg(all(test, any(target_os = "linux", target_os = "windows")))]
    pub(crate) fn adopt_a_claim_table_hand_over_of_a_test(
        &self,
        pool: [u8; 16],
        claim_table: &streamlib::sdk::context::GpuPoolClaimTableSharedRows,
        hand_over: streamlib_surface_client::GpuPoolClaimTableHandOver,
    ) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        let handle = claim_table.memfd();
        #[cfg(target_os = "windows")]
        let handle = claim_table.file_mapping();
        let handle = handle
            .try_clone_to_owned()
            .map_err(|failure| failure.to_string())?;
        self.gpu_pool_claim_tables
            .adopt_a_hand_over(pool, handle, hand_over)
    }

    /// The id the frame `exported` names is published under, a frame a tick
    /// of a program exported through this helper's own output ring, noted
    /// with the layout and completion value the tick left it with, as an
    /// acquire's answer is: the slot's key is read off the pool's claim
    /// table, which is handed over the first time a frame of the pool names
    /// a slot this helper does not know.
    pub(crate) fn published_frame_id_of_a_frame_a_tick_exported(
        &self,
        exported: GpuPoolSlotFrameDescriptorBody,
    ) -> Result<String, String> {
        let pool_slot_key = match self.gpu_pool_claim_tables.pool_slot_key_of(&exported) {
            Some(pool_slot_key) => pool_slot_key,
            None => {
                drop(
                    self.note_and_claim_the_pooled_gpu_frame_a_read_carries_refusing_by_message(
                        exported,
                    )?,
                );
                self.gpu_pool_claim_tables
                    .pool_slot_key_of(&exported)
                    .ok_or_else(|| {
                        format!(
                            "the engine exported a frame of row {} of a GPU pool whose claim \
                             table this helper was not handed, so it cannot name the frame",
                            exported.slot
                        )
                    })?
            }
        };
        let published_frame_id =
            published_frame_id_of_pool_slot(&pool_slot_key, exported.generation);
        self.gpu_pool_claim_tables.note_an_acquired_pooled_frame(
            &published_frame_id,
            GpuPoolSlotFrameDescriptorBody {
                timeline_value: 0,
                image_layout: 0,
                ..exported
            },
        );
        self.gpu_pool_claim_tables
            .note_the_layout_a_run_left(&published_frame_id, exported.image_layout);
        if exported.timeline_value != 0 {
            self.gpu_pool_claim_tables
                .note_the_timeline_value_a_run_signals(
                    &published_frame_id,
                    exported.timeline_value,
                );
        }
        Ok(published_frame_id)
    }
}
