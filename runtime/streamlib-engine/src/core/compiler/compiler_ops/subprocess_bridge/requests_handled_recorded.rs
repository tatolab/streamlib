// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a recording holds of the engine handling each request and frame program tick of a helper.

use std::cell::Cell;
use std::time::Instant;

use super::ParentSideOfOneSubprocessBridgeSharedByItsThreads;
use super::host_wait_on_the_gpu_logged::{A_FRAME_PROGRAM_TICK, op_of};
use crate::core::performance_recording::{EngineWork, HandledRequest, number_of_the_request};
use crate::iceoryx2::FrameProgramDelta;

impl ParentSideOfOneSubprocessBridgeSharedByItsThreads {
    /// Do `handle`, which answers the escalate `request` of `bytes` too, recorded while the project
    /// is. It waited for its turn since `asked_for_at`.
    pub(super) fn recorded_as_handling_a_request<Handled>(
        &self,
        request: &serde_json::Value,
        bytes: u64,
        asked_for_at: Instant,
        handle: impl FnOnce() -> Handled,
    ) -> Handled {
        let waited_for_its_turn = asked_for_at.elapsed();
        self.recorded_as_handling(None, handle, || HandledRequest {
            op: op_of(request).to_owned(),
            number: request
                .get("request_id")
                .and_then(serde_json::Value::as_str)
                .map(number_of_the_request),
            bytes,
            waited_for_its_turn: Some(waited_for_its_turn),
            answered_after: None,
        })
    }

    /// Do `handle`, which runs the tick of `delta` and is handed what to tell as the tick is
    /// answered ahead of its submission, recorded while the project is.
    pub(super) fn recorded_as_handling_a_tick<Handled>(
        &self,
        delta: &FrameProgramDelta,
        handle: impl FnOnce(&dyn Fn()) -> Handled,
    ) -> Handled {
        let began_at = Instant::now();
        let answered_after = Cell::new(None);
        self.recorded_as_handling(
            delta.beat_tick(),
            || handle(&|| answered_after.set(Some(began_at.elapsed()))),
            || HandledRequest {
                op: A_FRAME_PROGRAM_TICK.to_owned(),
                number: (delta.number_as_a_request != 0).then_some(delta.number_as_a_request),
                bytes: delta.arena_bytes_used.into(),
                waited_for_its_turn: None,
                answered_after: answered_after.get(),
            },
        )
    }

    /// Do `handle`, recorded as handling the request `what_it_was` answers, for the node's run on
    /// the beat's `beat_tick`, where the project is recorded as it begins.
    fn recorded_as_handling<Handled>(
        &self,
        beat_tick: Option<i64>,
        handle: impl FnOnce() -> Handled,
        what_it_was: impl FnOnce() -> HandledRequest,
    ) -> Handled {
        let recorded_for = self
            .recorder_of_its_project
            .as_ref()
            .filter(|recorder| recorder.a_recording_is_under_way())
            .and_then(|recorder| recorder.run_graphics_work_is_for(&self.node_run_id, beat_tick));
        let Some(recorded_for) = recorded_for else {
            return handle();
        };
        let began_at = Instant::now();
        let handled = handle();
        let elapsed = began_at.elapsed();
        recorded_for.record_engine_work(|| EngineWork::RequestHandled(what_it_was()), elapsed);
        handled
    }
}
