// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! When a node of this project finished each picture lately, and what each node did in a tick.

use streamlib_runtime_client_contract::local_api_wire_contract::{
    FinishedPicturesOnTheWire, NodeOfOneTickOnTheWire, PicturesFinishedOnTheWire,
    ReadProjectTickToolResult,
};

use uuid::Uuid;

use super::LoadedProjectInThisRuntime;
use crate::core::live_performance::milliseconds;
use crate::core::performance_recording::{ProjectTickOfARun, RowOfANodeInRecordings};

/// How far a viewer of a node's pictures was sent them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FinishedPicturesLastSent {
    /// The node's, another once it was renamed; `None` for one that has not run yet.
    row: Option<RowOfANodeInRecordings>,
    of_its_first_runs: u64,
    /// Which start of the project they were of.
    start: u64,
    tick_ms: Option<f64>,
}

impl LoadedProjectInThisRuntime {
    /// The pictures the node of the UUID `node` finished that a viewer last sent `last_sent`
    /// was not sent, beside what it is then last sent; `None` where nothing is new.
    pub(crate) fn pictures_finished_since(
        &self,
        node: Uuid,
        last_sent: Option<FinishedPicturesLastSent>,
    ) -> Option<(PicturesFinishedOnTheWire, FinishedPicturesLastSent)> {
        let recorder = self.performance_recorder();
        let project_clock = self
            .runtime_context
            .lock()
            .as_ref()
            .map(|runtime_context| runtime_context.project_clock.clone());
        let start = recorder.starts_so_far();
        let row = recorder.row_of_the_node_of(node);
        let sent_so_far =
            last_sent.filter(|last_sent| last_sent.start == start && last_sent.row == row);
        let finished = row.map(|row| {
            recorder.pictures_finished_lately_by(
                row,
                sent_so_far.map_or(0, |last_sent| last_sent.of_its_first_runs),
            )
        });
        let finished = finished.unwrap_or_default();
        let tick_ms = project_clock
            .as_ref()
            .and_then(|project_clock| project_clock.machine_ns_between_ticks())
            .map(|ns| milliseconds(ns as u64));
        let now_last_sent = FinishedPicturesLastSent {
            row,
            of_its_first_runs: finished.of_its_first_runs,
            start,
            tick_ms,
        };
        let nothing_is_new = finished.pictures.is_empty()
            && finished.untimed == 0
            && sent_so_far.is_some_and(|last_sent| last_sent.tick_ms == tick_ms);
        if nothing_is_new {
            return None;
        }
        let mut pictures = FinishedPicturesOnTheWire::default();
        for picture in finished.pictures {
            pictures.finished_at_us.push(picture.finished_at_ns / 1_000);
            pictures.tick.push(picture.tick.map(|tick| tick.index));
            pictures
                .beat_epoch
                .push(picture.tick.map(|tick| tick.beat_epoch));
            pictures
                .while_held
                .push(project_clock.as_ref().is_some_and(|project_clock| {
                    project_clock.was_held_at(picture.finished_at_ns as i64)
                }));
        }
        Some((
            PicturesFinishedOnTheWire {
                project_id: self.project_id().to_owned(),
                node: node.to_string(),
                starts_over: sent_so_far.is_none(),
                tick_ms,
                pictures,
                untimed: finished.untimed,
            },
            now_last_sent,
        ))
    }

    /// What each node did in the tick `tick` of the project's clock, one of the last minute, after
    /// its beat changed `beat_epoch` times.
    pub(crate) fn what_ran_in_the_tick(
        &self,
        tick: i64,
        beat_epoch: u64,
    ) -> ReadProjectTickToolResult {
        let nodes = self
            .performance_recorder()
            .what_ran_lately_in(ProjectTickOfARun {
                index: tick,
                beat_epoch,
            })
            .into_iter()
            .map(|(did, node_uuid, node)| NodeOfOneTickOnTheWire {
                node_id: node_uuid.to_string(),
                node,
                runs: did.runs,
                began_at_us: did.began_at_ns / 1_000,
                took_ms: milliseconds(did.took_ns),
                processor_ms: did.processor_time_ns.map(milliseconds),
                graphics_ms: did.graphics_time_ns.map(milliseconds),
            })
            .collect();
        ReadProjectTickToolResult { nodes }
    }
}
