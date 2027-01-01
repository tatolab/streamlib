// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What the graphics card says of itself while a project is recorded, read about once a second on a
//! thread of its own, as a reading may take the driver a while.

use std::sync::{Arc, Weak};
use std::thread::JoinHandle;
use std::time::Duration;

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};

use streamlib_runtime_client_contract::local_api_wire_contract::{
    GraphicsCardDuringARecording, LowestAndHighestReading,
};

use super::finished_events_awaiting_their_file::{
    FinishedEventOfARecording, FinishedEventsAwaitingTheirFile,
};
use super::performance_recorder_of_one_project::PerformanceRecorderOfOneProject;
use crate::core::media_clock::MediaClock;

const TIME_BETWEEN_READINGS: Duration = Duration::from_secs(1);

/// One figure of the graphics card's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum FigureOfTheGraphicsCard {
    /// How much of the last while it was busy with any program's work, in percent.
    Busy,
    /// The clock of its graphics cores, in MHz.
    Clock,
    /// In degrees Celsius.
    Temperature,
    /// In watts.
    Power,
    /// The memory every program holds on it, in billions of bytes.
    MemoryOfEveryProgram,
    /// The memory the runtime's own process holds on it, in billions of bytes.
    MemoryOfTheRuntime,
    /// What of that its textures, targets and frames take, in billions of bytes.
    MemoryOfPictures,
    /// What of it the vertices and indices of meshes take, and what ray tracing structures are
    /// built from.
    MemoryOfMeshes,
    /// What of it the structures rays are traced through take.
    MemoryOfRayTracingStructures,
    /// What of it every other buffer the runtime made takes.
    MemoryOfOtherBuffers,
}

/// What the graphics card said of itself at one moment. A figure it does not give is left out.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct ReadingsOfTheGraphicsCard {
    pub(crate) at_ns: u64,
    pub(crate) figures: Vec<(FigureOfTheGraphicsCard, f64)>,
}

/// Reads the graphics card's figures as they are now.
pub(crate) trait ReadsTheGraphicsCard: Send {
    /// Every figure the card gives.
    fn read(&mut self) -> Vec<(FigureOfTheGraphicsCard, f64)>;
}

/// The thread that reads the graphics card for one recording, which has ended once this is let go
/// of.
#[derive(Debug)]
pub(super) struct GraphicsCardReadForARecording {
    /// Never sent on: the thread ends as it is dropped.
    until_dropped: Option<Sender<std::convert::Infallible>>,
    thread: Option<JoinHandle<()>>,
}

impl GraphicsCardReadForARecording {
    /// Hand what `reads_the_card` answers, now and every second, to the recording `finished_events`
    /// await the file of. `None` where its thread does not start, with that logged.
    pub(super) fn start(
        reads_the_card: Box<dyn ReadsTheGraphicsCard>,
        recorder: Arc<PerformanceRecorderOfOneProject>,
        finished_events: &Arc<FinishedEventsAwaitingTheirFile>,
    ) -> Option<Self> {
        let (until_dropped, dropped) = crossbeam_channel::bounded(0);
        let finished_events = Arc::downgrade(finished_events);
        std::thread::Builder::new()
            .name("graphics-card-readings".to_owned())
            .spawn(move || {
                read_until_dropped(reads_the_card, &recorder, &finished_events, &dropped)
            })
            .inspect_err(|failure| {
                tracing::warn!("A recording has no line of the graphics card's figures: {failure}");
            })
            .ok()
            .map(|thread| Self {
                until_dropped: Some(until_dropped),
                thread: Some(thread),
            })
    }
}

impl Drop for GraphicsCardReadForARecording {
    /// Waits for a reading under way, so that none is with the driver as the engine ends.
    fn drop(&mut self) {
        self.until_dropped = None;
        if let Some(Err(_)) = self.thread.take().map(JoinHandle::join) {
            tracing::warn!("Reading the graphics card for a recording ended early");
        }
    }
}

fn read_until_dropped(
    mut reads_the_card: Box<dyn ReadsTheGraphicsCard>,
    recorder: &PerformanceRecorderOfOneProject,
    finished_events: &Weak<FinishedEventsAwaitingTheirFile>,
    dropped: &Receiver<std::convert::Infallible>,
) {
    let mut next_reading_at = MediaClock::now();
    loop {
        let figures = reads_the_card.read();
        let now = MediaClock::now();
        let Some(finished_events) = finished_events.upgrade() else {
            return;
        };
        if !figures.is_empty() {
            recorder.hold_for_the_recording_of(
                &finished_events,
                FinishedEventOfARecording::GraphicsCard(Box::new(ReadingsOfTheGraphicsCard {
                    at_ns: now.as_nanos() as u64,
                    figures,
                })),
            );
        }
        drop(finished_events);
        next_reading_at = (next_reading_at + TIME_BETWEEN_READINGS).max(now);
        match dropped.recv_timeout(next_reading_at.saturating_sub(now)) {
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
            Ok(never) => match never {},
        }
    }
}

/// Take `readings` into what a recording says of its card.
pub(super) fn take_into(
    during_the_recording: &mut Option<GraphicsCardDuringARecording>,
    readings: &ReadingsOfTheGraphicsCard,
) {
    for &(figure, value) in &readings.figures {
        let range = match figure {
            FigureOfTheGraphicsCard::Clock => {
                &mut during_the_recording.get_or_insert_default().clock_mhz
            }
            FigureOfTheGraphicsCard::Temperature => {
                &mut during_the_recording
                    .get_or_insert_default()
                    .temperature_celsius
            }
            _ => continue,
        };
        let value = value as u32;
        *range = Some(range.map_or(
            LowestAndHighestReading {
                lowest: value,
                highest: value,
            },
            |range| LowestAndHighestReading {
                lowest: range.lowest.min(value),
                highest: range.highest.max(value),
            },
        ));
    }
}

#[cfg(test)]
mod tests;
