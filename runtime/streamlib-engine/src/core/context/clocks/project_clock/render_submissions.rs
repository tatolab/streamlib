// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The GPU submissions of a project's renders, published on its clock board beside the clock,
//! so a helper running work on the GPU outside the engine's queues runs it while the GPU is free
//! of them.

use streamlib_ipc_types::ProjectRenderSubmissionsBoardEntry;

use super::ProjectClock;

/// One render submission: a frame program tick a node ran, as the engine answered it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RenderSubmission {
    /// When the engine began the tick, before it went to the GPU's queue, on the machine's
    /// monotonic clock, in nanoseconds.
    pub(crate) tick_began_at_machine_ns: i64,
    /// When it went to the GPU's queue, on the machine's monotonic clock, in nanoseconds.
    pub(crate) submitted_at_machine_ns: i64,
    /// How long after the same render's submission before it this one went; zero for its first.
    pub(crate) render_cadence_ns: i64,
    /// How long the GPU is expected to take on it; zero when nothing says yet.
    pub(crate) gpu_execution_ns: i64,
    /// The render's frames still on the GPU when it went, it included.
    pub(crate) frames_in_flight: u32,
    /// Whether the engine waited for the GPU to finish it before answering.
    pub(crate) completed_before_its_answer: bool,
}

/// The render submissions `before` holds, with `submission` one more.
///
/// The GPU takes a submission's expected time from when it went to the queue, or from when the
/// ones before it are expected to finish where that is later, as one queue runs them in order;
/// one the engine waited for has finished by its answer, and every one before it with it. Only
/// the submissions published as going before its tick began are known to be before it: when
/// another went later, the work expected of it is kept.
///
/// Each render's thread reads the time before it publishes, so a submission older than the
/// newest can arrive after it: it is counted and its work queued, and the newest stays the
/// board's newest.
pub(crate) fn render_submissions_after_one_more(
    before: ProjectRenderSubmissionsBoardEntry,
    submission: RenderSubmission,
) -> ProjectRenderSubmissionsBoardEntry {
    let it_is_the_newest =
        submission.submitted_at_machine_ns >= before.newest_submitted_at_machine_ns;
    let gpu_starts_on_it_at_machine_ns = before
        .gpu_free_of_the_renders_at_machine_ns
        .max(submission.submitted_at_machine_ns);
    let every_one_published_went_before_its_tick_began =
        before.newest_submitted_at_machine_ns <= submission.tick_began_at_machine_ns;
    let gpu_free_of_the_renders_at_machine_ns = match (
        submission.completed_before_its_answer,
        every_one_published_went_before_its_tick_began,
    ) {
        (true, true) => submission.submitted_at_machine_ns,
        (true, false) => gpu_starts_on_it_at_machine_ns,
        (false, _) => {
            gpu_starts_on_it_at_machine_ns.saturating_add(submission.gpu_execution_ns.max(0))
        }
    };
    let submissions_published = before.submissions_published.saturating_add(1);
    if !it_is_the_newest {
        return ProjectRenderSubmissionsBoardEntry {
            submissions_published,
            gpu_free_of_the_renders_at_machine_ns,
            ..before
        };
    }
    ProjectRenderSubmissionsBoardEntry {
        submissions_published,
        newest_submitted_at_machine_ns: submission.submitted_at_machine_ns,
        newest_render_cadence_ns: submission.render_cadence_ns,
        newest_gpu_execution_ns: submission.gpu_execution_ns,
        gpu_free_of_the_renders_at_machine_ns,
        frames_in_flight_at_the_newest: submission.frames_in_flight,
        reserved: 0,
    }
}

impl ProjectClock {
    /// Publish `submission` as the newest of the project's render submissions to every helper
    /// reading this clock's board; nothing before the clock is published on one.
    pub(crate) fn publish_a_render_submission(&self, submission: RenderSubmission) {
        if let Some(board) = &self.board_read_by_helpers {
            board.publish_one_more_render_submission(|before| {
                render_submissions_after_one_more(before, submission)
            });
        }
    }
}
