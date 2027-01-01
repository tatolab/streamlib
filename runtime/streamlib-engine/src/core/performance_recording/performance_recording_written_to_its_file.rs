// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Weak};
use std::time::Duration;

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use parking_lot::{Condvar, Mutex};

use streamlib_project_repository::ProjectTransactionAuthor;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    EndOfASavedRecording, EventsOfASavedRecording, GraphicsCardDuringARecording,
    HowThreadsWereSeenOnTheirCores, RecordingUnderWaySoFar, StopRecordingToolResult,
    WhyARecordingEndedOnTheWire,
};

use super::finished_events_awaiting_their_file::{
    FinishedEventOfARecording, FinishedEventsAwaitingTheirFile,
};
use super::machine_clocks_a_recording_reads::time_since_boot_ns;
use super::perfetto_trace_encoding::{
    ClocksAsARecordingBegan, EndOfARecording, PerfettoTraceEncoder,
};
use super::performance_recorder_of_one_project::PerformanceRecorderOfOneProject;
use super::processes_of_the_project::{ProcessesOfTheProject, ReadsWhatAProcessUses};
use super::readings_of_the_graphics_card::{GraphicsCardReadForARecording, ReadsTheGraphicsCard};
use super::saved_performance_recordings::{SavedPerformanceRecordings, WhatARecordingIsOf};
use super::threads_of_the_project_on_their_cores::{
    BeginsToSeeAThread, ThreadsOfTheProjectOnTheirCores,
};
use crate::core::media_clock::MediaClock;
use crate::core::{Error, Result};

/// How often a recording's thread takes the finished runs out and writes them.
const TIME_BETWEEN_WRITES: Duration = Duration::from_millis(100);

/// How long a recording that ends waits for the graphics passes of its last runs, which a node reads
/// as it next draws: a few frames of a slow project.
const LONGEST_WAIT_FOR_THE_LAST_PASSES: Duration = Duration::from_millis(250);

/// What a recording asks the system beside what the project tells it; nothing by default.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct WhatARecordingAsksTheSystem {
    /// `None` leaves a recording the cores its runs began and ended on.
    pub(super) begins_to_see_a_thread: Option<BeginsToSeeAThread>,
    pub(super) reads_what_a_process_uses: Option<ReadsWhatAProcessUses>,
}

/// One recording, under way on its own thread until it ends and answering how it ended after.
#[derive(Debug)]
pub(super) struct PerformanceRecordingWrittenToItsFile {
    pub(super) recording_id: String,
    pub(super) project_id: String,
    pub(super) path: PathBuf,
    pub(super) began_at_monotonic_ns: u64,
    recorder: Arc<PerformanceRecorderOfOneProject>,
    /// Its thread's own, let go of with it.
    finished_events: Weak<FinishedEventsAwaitingTheirFile>,
    ask_it_to_end: Sender<WhyARecordingEndedOnTheWire>,
    how_it_ended: Arc<HowARecordingEnded>,
}

#[derive(Debug, Default)]
struct HowARecordingEnded {
    /// The saved recording, or the words of the failure its thread ended with.
    outcome: Mutex<Option<std::result::Result<StopRecordingToolResult, String>>>,
    it_ended: Condvar,
}

impl PerformanceRecordingWrittenToItsFile {
    /// Record `what_it_is_of`, whose nodes hand their runs to `recorder`, into a new file among
    /// `saved` for `at_most`.
    pub(super) fn start(
        recording_id: String,
        mut what_it_is_of: WhatARecordingIsOf,
        reads_the_graphics_card: Option<Box<dyn ReadsTheGraphicsCard>>,
        asks_the_system: WhatARecordingAsksTheSystem,
        recorder: Arc<PerformanceRecorderOfOneProject>,
        saved: Arc<SavedPerformanceRecordings>,
        at_most: Duration,
    ) -> Result<Arc<Self>> {
        let nodes = std::mem::take(&mut what_it_is_of.nodes);
        let (path, file) = saved.begin(&recording_id, &what_it_is_of, &nodes)?;
        let (ask_it_to_end, asked_to_end) = crossbeam_channel::bounded(1);
        let how_it_ended = Arc::new(HowARecordingEnded::default());
        let project_id = what_it_is_of.project_id.clone();
        let monotonic_ns = MediaClock::now().as_nanos() as u64;
        let clocks = ClocksAsARecordingBegan {
            monotonic_ns,
            // Perfetto times a file on this clock, so one always reads it.
            since_boot_ns: time_since_boot_ns().unwrap_or(monotonic_ns),
        };
        let finished_events = Arc::new(
            FinishedEventsAwaitingTheirFile::of_a_recording_begun_at(monotonic_ns)
                .counting(what_it_is_of.graphics_work()),
        );
        recorder.hand_each_finished_run_to(Arc::clone(&finished_events));
        let graphics_card_read = reads_the_graphics_card.and_then(|reads_the_card| {
            GraphicsCardReadForARecording::start(
                reads_the_card,
                Arc::clone(&recorder),
                &finished_events,
            )
        });
        let recorder_a_marker_is_added_through = Arc::clone(&recorder);
        let finished_events_a_marker_joins = Arc::downgrade(&finished_events);
        let answered_as_its_thread_ends = AnsweredAsTheRecordingsThreadEnds {
            recording_id: recording_id.clone(),
            recorder: Arc::clone(&recorder),
            saved: Arc::clone(&saved),
            how_it_ended: Arc::clone(&how_it_ended),
            graphics_card: None,
            threads_on_cores: None,
            outcome: Err("the recording's thread ended before its file was whole".to_owned()),
        };
        let its_thread = RecordingThread {
            recording_id: recording_id.clone(),
            file,
            recorder,
            saved: Arc::clone(&saved),
            finished_events,
            asked_to_end,
            began_at: Duration::from_nanos(monotonic_ns),
            at_most,
            threads: ThreadsOfTheProjectOnTheirCores::seen_by(
                asks_the_system.begins_to_see_a_thread,
                monotonic_ns,
            ),
            processes: ProcessesOfTheProject::read_by(asks_the_system.reads_what_a_process_uses),
            _graphics_card_read: graphics_card_read,
        };
        let saved_as = {
            let (recording_id, project_id, path) =
                (recording_id.clone(), project_id.clone(), path.clone());
            move |end: &EndOfARecording| StopRecordingToolResult {
                recording_id,
                project_id,
                path,
                recorded_for_ms: end.recorded_for_ns / 1_000_000,
                events_recorded: end.events_recorded,
                events_lost: end.events_lost,
                ended_because: end.ended_because,
            }
        };
        std::thread::Builder::new()
            .name("performance-recording".to_owned())
            .spawn({
                let path = path.clone();
                move || {
                    // The closure takes the whole of it, dropped as the thread ends.
                    let mut answered_as_its_thread_ends = answered_as_its_thread_ends;
                    let outcome = its_thread
                        .record_until_it_ends(what_it_is_of, clocks)
                        .map(|end| {
                            answered_as_its_thread_ends.graphics_card = end.graphics_card;
                            answered_as_its_thread_ends.threads_on_cores =
                                Some(end.threads_on_cores);
                            saved_as(&end)
                        })
                        .map_err(|failure| {
                            format!(
                                "the recording's file {} could not be written: {failure}",
                                path.display()
                            )
                        });
                    match &outcome {
                        Ok(saved) => tracing::info!(
                            "Saved the recording {} to {}: {} events, {} lost",
                            saved.recording_id,
                            saved.path.display(),
                            saved.events_recorded,
                            saved.events_lost
                        ),
                        Err(words) => tracing::error!("{words}"),
                    }
                    answered_as_its_thread_ends.outcome = outcome;
                }
            })
            .map_err(|failure| {
                // The recording that never began is refused below either way.
                let _ = saved.delete(&recording_id);
                Error::Runtime(format!("a recording's thread did not start: {failure}"))
            })?;
        Ok(Arc::new(Self {
            recording_id,
            project_id,
            path,
            began_at_monotonic_ns: monotonic_ns,
            recorder: recorder_a_marker_is_added_through,
            finished_events: finished_events_a_marker_joins,
            ask_it_to_end,
            how_it_ended,
        }))
    }

    /// Add the marker `name`, by `author`, as of now, and answer how many nanoseconds after it
    /// began that is; `None` once it ended, or while its thread is too far behind to take one.
    pub(super) fn add_a_marker(
        &self,
        name: &str,
        author: &ProjectTransactionAuthor,
    ) -> Option<u64> {
        let finished_events = self.finished_events.upgrade()?;
        let at_ns = MediaClock::now().as_nanos() as u64;
        self.recorder
            .record_a_marker(&finished_events, name, author, at_ns)
            .then(|| at_ns.saturating_sub(self.began_at_monotonic_ns))
    }

    /// Whether its thread is still recording.
    pub(super) fn is_under_way(&self) -> bool {
        self.how_it_ended.outcome.lock().is_none()
    }

    /// End it, for the reason `because` when nothing ended it before, and answer the recording
    /// once its file is whole.
    pub(super) fn end_and_wait_until_it_is_saved(
        &self,
        because: WhyARecordingEndedOnTheWire,
    ) -> Result<StopRecordingToolResult> {
        // Refused when it was asked before or its thread has ended: it ends either way.
        let _ = self.ask_it_to_end.try_send(because);
        let mut outcome = self.how_it_ended.outcome.lock();
        loop {
            if let Some(outcome) = outcome.as_ref() {
                return outcome.clone().map_err(Error::Runtime);
            }
            self.how_it_ended.it_ended.wait(&mut outcome);
        }
    }
}

/// Ends the recording of a project however the recording's thread ends, a panic included, and
/// answers `outcome` to whoever waits for it.
struct AnsweredAsTheRecordingsThreadEnds {
    recording_id: String,
    recorder: Arc<PerformanceRecorderOfOneProject>,
    saved: Arc<SavedPerformanceRecordings>,
    how_it_ended: Arc<HowARecordingEnded>,
    graphics_card: Option<GraphicsCardDuringARecording>,
    threads_on_cores: Option<HowThreadsWereSeenOnTheirCores>,
    outcome: std::result::Result<StopRecordingToolResult, String>,
}

impl Drop for AnsweredAsTheRecordingsThreadEnds {
    fn drop(&mut self) {
        // Before the answer: another recording may start as soon as this one has ended.
        self.recorder.hand_no_more_finished_runs();
        self.recorder.let_go_of_every_helper_board();
        self.saved.end(
            &self.recording_id,
            self.outcome
                .as_ref()
                .ok()
                .map(|saved| EndOfASavedRecording {
                    recorded_for_ms: saved.recorded_for_ms,
                    events: Some(EventsOfASavedRecording {
                        recorded: saved.events_recorded,
                        lost: saved.events_lost,
                    }),
                    because: saved.ended_because,
                    graphics_card: self.graphics_card,
                    threads_on_cores: self.threads_on_cores,
                }),
        );
        *self.how_it_ended.outcome.lock() = Some(self.outcome.clone());
        self.how_it_ended.it_ended.notify_all();
    }
}

struct RecordingThread {
    recording_id: String,
    file: std::fs::File,
    recorder: Arc<PerformanceRecorderOfOneProject>,
    saved: Arc<SavedPerformanceRecordings>,
    finished_events: Arc<FinishedEventsAwaitingTheirFile>,
    asked_to_end: Receiver<WhyARecordingEndedOnTheWire>,
    /// On the machine's monotonic clock.
    began_at: Duration,
    at_most: Duration,
    threads: ThreadsOfTheProjectOnTheirCores,
    processes: ProcessesOfTheProject,
    _graphics_card_read: Option<GraphicsCardReadForARecording>,
}

impl RecordingThread {
    fn record_until_it_ends(
        mut self,
        what_it_is_of: WhatARecordingIsOf,
        clocks: ClocksAsARecordingBegan,
    ) -> std::io::Result<EndOfARecording> {
        let mut encoded = Vec::new();
        let mut encoder =
            PerfettoTraceEncoder::opening_the_file(what_it_is_of, clocks, &mut encoded);
        let mut events_recorded = 0;
        let mut lost_by_the_last_write = 0;
        let mut lost_at_the_earliest_ns = 0;
        events_recorded += self.encode_where_the_threads_were(None, &mut encoder, &mut encoded);
        loop {
            let ended_because = self.why_it_ended_by_the_next_write();
            if ended_because.is_some() {
                self.recorder.hand_no_more_finished_runs();
            }
            let recorded_for = MediaClock::now().saturating_sub(self.began_at);
            let threads_until_ns = ended_because
                .is_some()
                .then(|| (self.began_at + recorded_for).as_nanos() as u64);
            events_recorded +=
                self.encode_where_the_threads_were(threads_until_ns, &mut encoder, &mut encoded);
            events_recorded += self.encode_what_the_processes_use(&mut encoder, &mut encoded);
            if ended_because.is_some() {
                self.finished_events
                    .end_once_the_submissions_on_the_card_are_read(
                        LONGEST_WAIT_FOR_THE_LAST_PASSES,
                    );
            }
            self.recorder
                .hand_what_every_helper_wrote_to(&self.finished_events);
            events_recorded += self.encode_what_waits(&mut encoder, &mut encoded);
            let recorded_for_ns = recorded_for.as_nanos() as u64;
            let events_lost = self.finished_events.lost();
            let lost_by_ns = if ended_because.is_some() {
                recorded_for_ns
            } else {
                MediaClock::now().saturating_sub(self.began_at).as_nanos() as u64
            };
            if events_lost > lost_by_the_last_write {
                encoder.append_events_lost(
                    events_lost - lost_by_the_last_write,
                    lost_at_the_earliest_ns..lost_by_ns,
                    &mut encoded,
                );
            }
            lost_by_the_last_write = events_lost;
            lost_at_the_earliest_ns = lost_by_ns;
            let end = ended_because.map(|ended_because| EndOfARecording {
                recorded_for_ns,
                events_recorded,
                events_lost,
                ended_because,
                graphics_card: encoder.graphics_card_so_far(),
                threads_on_cores: self.threads.how_they_were_seen(),
            });
            if let Some(end) = end {
                encoder.append_the_end(end, &mut encoded);
            }
            self.file.write_all(&encoded)?;
            encoded.clear();
            if let Some(end) = end {
                self.file.sync_all()?;
                self.keep_the_meshes_counted();
                self.keep_the_shader_numbers_told();
                return Ok(end);
            }
            self.saved.note_what_it_holds_so_far(
                &self.recording_id,
                RecordingUnderWaySoFar {
                    recorded_for_ms: recorded_for.as_millis() as u64,
                    events: EventsOfASavedRecording {
                        recorded: events_recorded,
                        lost: events_lost,
                    },
                },
            );
        }
    }

    /// Keep what the recording, which ended, counted of each mesh beside its file, where it counted
    /// any. The recording itself is whole without it.
    fn keep_the_meshes_counted(&self) {
        let Some(counted) = self.finished_events.take_the_meshes_counted() else {
            return;
        };
        let meshes = counted.totals(|row| self.recorder.node_of_the_row(row));
        if let Err(failure) = self.saved.keep_the_meshes_of(&self.recording_id, &meshes) {
            tracing::error!(
                "What the recording {} counted of each mesh is not kept: {failure}",
                self.recording_id
            );
        }
    }

    /// Keep what the shaders of the recording, which ended, told beside its file, where it asked for
    /// it. The recording itself is whole without it.
    fn keep_the_shader_numbers_told(&self) {
        let Some(told) = self.finished_events.take_the_shader_numbers_told() else {
            return;
        };
        let numbers = told.totals(|row| self.recorder.node_of_the_row(row));
        if let Err(failure) = self
            .saved
            .keep_the_shader_numbers_of(&self.recording_id, &numbers)
        {
            tracing::error!(
                "What the shaders of the recording {} told is not kept: {failure}",
                self.recording_id
            );
        }
    }

    /// Wait until the next write is due, or less when the recording ends before it, and answer
    /// why it ended when it did.
    fn why_it_ended_by_the_next_write(&self) -> Option<WhyARecordingEndedOnTheWire> {
        let left = self
            .at_most
            .saturating_sub(MediaClock::now().saturating_sub(self.began_at));
        match self
            .asked_to_end
            .recv_timeout(left.min(TIME_BETWEEN_WRITES))
        {
            Ok(because) => Some(because),
            Err(RecvTimeoutError::Timeout) if left <= TIME_BETWEEN_WRITES => {
                Some(WhyARecordingEndedOnTheWire::ReachedItsLimit)
            }
            Err(RecvTimeoutError::Timeout) => self
                .saved
                .the_disk_is_nearly_full()
                .then_some(WhyARecordingEndedOnTheWire::DiskNearlyFull),
            Err(RecvTimeoutError::Disconnected) => {
                Some(WhyARecordingEndedOnTheWire::RuntimeShutDown)
            }
        }
    }

    /// Append where each thread that ran a node was since this last did to `encoded`, to the end of
    /// the recording where that is at `ended_at_ns`, and answer how many times that was.
    fn encode_where_the_threads_were(
        &mut self,
        ended_at_ns: Option<u64>,
        encoder: &mut PerfettoTraceEncoder,
        encoded: &mut Vec<u8>,
    ) -> u64 {
        let mut times = 0;
        let mut encode = |time| {
            encoder.append_a_time_of_a_thread(
                &time,
                |row| self.recorder.node_of_the_row(row),
                encoded,
            );
            times += 1;
        };
        let lost = self.threads.take_the_times_that_ended(&mut encode);
        self.finished_events.count_lost(lost);
        match ended_at_ns {
            Some(ended_at_ns) => self.threads.end_each_time_under_way(ended_at_ns, encode),
            None => self.threads.see(
                self.recorder.threads_of_the_nodes(),
                || MediaClock::now().as_nanos() as u64,
                encode,
            ),
        }
        times
    }

    /// Append what each process of the project uses to `encoded` where that is due, and answer how
    /// many figures that was.
    fn encode_what_the_processes_use(
        &mut self,
        encoder: &mut PerfettoTraceEncoder,
        encoded: &mut Vec<u8>,
    ) -> u64 {
        let now = MediaClock::now();
        if !self.processes.are_due(now) {
            return 0;
        }
        let mut figures = 0;
        let processes = self.recorder.processes_of_the_project();
        self.processes.read(&processes, now, |told| {
            encoder.append_a_figure_of_a_process(
                &told,
                |row| self.recorder.node_of_the_row(row),
                encoded,
            );
            figures += 1;
        });
        figures
    }

    /// Append what waits to `encoded`, no more than the queue holds, since one filled as fast as
    /// it is emptied would never end this, and answer how many bars and numbers that was.
    fn encode_what_waits(&self, encoder: &mut PerfettoTraceEncoder, encoded: &mut Vec<u8>) -> u64 {
        std::iter::from_fn(|| self.finished_events.take_the_oldest())
            .take(FinishedEventsAwaitingTheirFile::MOST_HELD)
            .map(|mut event| {
                if let FinishedEventOfARecording::MarkedMessage(marked) = &mut event {
                    self.recorder.name_the_sender_of(&mut marked.marked);
                }
                encoder.append_an_event(&event, |row| self.recorder.node_of_the_row(row), encoded);
                event.bars()
            })
            .sum()
    }
}
