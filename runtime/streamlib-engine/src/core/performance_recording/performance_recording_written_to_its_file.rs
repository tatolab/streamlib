// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use parking_lot::{Condvar, Mutex};

use streamlib_runtime_client_contract::local_api_wire_contract::{
    StopRecordingToolResult, WhyARecordingEndedOnTheWire,
};

use super::finished_node_run::FinishedNodeRunsAwaitingTheirFile;
use super::perfetto_trace_encoding::{
    ClocksAsARecordingBegan, EndOfARecording, PerfettoTraceEncoder, ProjectNamedInItsRecording,
};
use super::performance_recorder_of_one_project::{NodeOfARow, PerformanceRecorderOfOneProject};
use crate::core::media_clock::MediaClock;
use crate::core::{Error, Result};

/// How often a recording's thread takes the finished runs out and writes them.
const TIME_BETWEEN_WRITES: Duration = Duration::from_millis(100);

/// One recording, under way on its own thread until it ends and answering how it ended after.
#[derive(Debug)]
pub(super) struct PerformanceRecordingWrittenToItsFile {
    pub(super) recording_id: String,
    pub(super) project_id: String,
    pub(super) path: PathBuf,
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
    /// Record `project`, whose nodes hand their runs to `recorder`, into a new file at `path`
    /// for `at_most`.
    pub(super) fn start(
        recording_id: String,
        project: ProjectNamedInItsRecording,
        recorder: Arc<PerformanceRecorderOfOneProject>,
        path: PathBuf,
        at_most: Duration,
    ) -> Result<Arc<Self>> {
        let file = create_a_new_owner_only_file(&path).map_err(|failure| {
            Error::Runtime(format!(
                "the recording's file {} could not be made: {failure}",
                path.display()
            ))
        })?;
        let (ask_it_to_end, asked_to_end) = crossbeam_channel::bounded(1);
        let how_it_ended = Arc::new(HowARecordingEnded::default());
        let project_id = project.project_id.clone();
        let its_thread = RecordingThread {
            file,
            recorder,
            finished_node_runs: Arc::new(FinishedNodeRunsAwaitingTheirFile::new()),
            asked_to_end,
            at_most,
        };
        let saved_as = {
            let (recording_id, project_id, path) =
                (recording_id.clone(), project_id.clone(), path.clone());
            move |end: EndOfARecording| StopRecordingToolResult {
                recording_id,
                project_id,
                path,
                recorded_for_ms: end.recorded_for_ns / 1_000_000,
                events_recorded: end.events_recorded,
                events_lost: end.events_lost,
                ended_because: end.ended_because,
            }
        };
        let answered_when_it_ends = Arc::clone(&how_it_ended);
        std::thread::Builder::new()
            .name("performance-recording".to_owned())
            .spawn({
                let path = path.clone();
                move || {
                    let outcome = its_thread
                        .record_until_it_ends(project)
                        .map(saved_as)
                        .map_err(|failure| {
                            format!(
                                "the recording's file {} could not be written: {failure}",
                                path.display()
                            )
                        });
                    match &outcome {
                        Ok(saved) => tracing::info!(
                            "Saved the recording {} to {}: {} node runs, {} lost",
                            saved.recording_id,
                            saved.path.display(),
                            saved.events_recorded,
                            saved.events_lost
                        ),
                        Err(words) => tracing::error!("{words}"),
                    }
                    *answered_when_it_ends.outcome.lock() = Some(outcome);
                    answered_when_it_ends.it_ended.notify_all();
                }
            })
            .map_err(|failure| {
                Error::Runtime(format!("a recording's thread did not start: {failure}"))
            })?;
        Ok(Arc::new(Self {
            recording_id,
            project_id,
            path,
            ask_it_to_end,
            how_it_ended,
        }))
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

struct RecordingThread {
    file: std::fs::File,
    recorder: Arc<PerformanceRecorderOfOneProject>,
    finished_node_runs: Arc<FinishedNodeRunsAwaitingTheirFile>,
    asked_to_end: Receiver<WhyARecordingEndedOnTheWire>,
    at_most: Duration,
}

impl RecordingThread {
    fn record_until_it_ends(
        mut self,
        project: ProjectNamedInItsRecording,
    ) -> std::io::Result<EndOfARecording> {
        let clocks = clocks_now();
        let began_at = Duration::from_nanos(clocks.monotonic_ns);
        let mut encoded = Vec::new();
        let mut encoder = PerfettoTraceEncoder::opening_the_file(project, clocks, &mut encoded);
        self.recorder
            .hand_each_finished_run_to(Arc::clone(&self.finished_node_runs));
        let mut events_recorded = 0;
        let mut ended_because = None;
        let written = loop {
            let left = self
                .at_most
                .saturating_sub(MediaClock::now().saturating_sub(began_at));
            match self
                .asked_to_end
                .recv_timeout(left.min(TIME_BETWEEN_WRITES))
            {
                Ok(because) => ended_because = Some(because),
                Err(RecvTimeoutError::Timeout) if left <= TIME_BETWEEN_WRITES => {
                    ended_because = Some(WhyARecordingEndedOnTheWire::ReachedItsLimit);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    ended_because = Some(WhyARecordingEndedOnTheWire::RuntimeShutDown);
                }
            }
            if ended_because.is_some() {
                self.recorder.hand_no_more_finished_runs();
            }
            // A queue filled as fast as it is emptied would hold this turn open for good.
            let mut taken_this_turn = 0;
            while taken_this_turn < FinishedNodeRunsAwaitingTheirFile::MOST_HELD
                && let Some(finished_node_run) = self.finished_node_runs.take_the_oldest()
            {
                taken_this_turn += 1;
                encoder.append_a_node_run(
                    &finished_node_run,
                    || {
                        self.recorder
                            .node_of_the_row(finished_node_run.row)
                            .unwrap_or_else(|| NodeOfARow {
                                node_uuid: None,
                                node_name: "unknown".to_owned(),
                            })
                    },
                    &mut encoded,
                );
            }
            events_recorded += taken_this_turn as u64;
            if let Err(failure) = self.file.write_all(&encoded) {
                break Err(failure);
            }
            encoded.clear();
            if let Some(ended_because) = ended_because {
                break Ok(ended_because);
            }
        };
        self.recorder.hand_no_more_finished_runs();
        let end = EndOfARecording {
            recorded_for_ns: MediaClock::now().saturating_sub(began_at).as_nanos() as u64,
            events_recorded,
            events_lost: self.finished_node_runs.lost(),
            ended_because: written?,
        };
        encoder.append_the_end(end, &mut encoded);
        self.file.write_all(&encoded)?;
        self.file.sync_all()?;
        Ok(end)
    }
}

fn create_a_new_owner_only_file(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

fn clocks_now() -> ClocksAsARecordingBegan {
    let monotonic_ns = MediaClock::now().as_nanos() as u64;
    ClocksAsARecordingBegan {
        monotonic_ns,
        since_boot_ns: time_since_boot_ns().unwrap_or(monotonic_ns),
        since_the_unix_epoch_ns: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since_the_unix_epoch| {
                since_the_unix_epoch.as_nanos() as u64
            }),
    }
}

/// The time since the machine booted, its sleep included, where the platform has a clock of it.
fn time_since_boot_ns() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let mut timespec = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `timespec` is a valid stack slot for the call to write.
        let answered = unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut timespec) };
        (answered == 0).then(|| {
            Duration::new(timespec.tv_sec as u64, timespec.tv_nsec as u32).as_nanos() as u64
        })
    }
    #[cfg(not(target_os = "linux"))]
    None
}
