// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The one reading of whether a batch's queue submission has completed, and
//! of when a batch still running is taken for a hung GPU: a graphics batch
//! handed off at its submit, read at the helper's next batch and at its
//! teardown, and a node's frame counted against its project's budget of
//! frames in flight, both read here, never blocking.

#[cfg(all(test, target_os = "linux"))]
use std::time::Duration;
use std::time::Instant;

use super::GpuContext;
use crate::core::rhi::GpuQueueSubmissionsSnapshot;
use crate::core::{Error, Result};

/// What reading whether a batch completed found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BatchCompletionRead {
    /// Its queue value is reached: the batch's submission has completed, and
    /// what it holds until then, its recorder among it, may be let go of.
    Completed,
    /// A value it signals on a surface it writes is reached and its queue
    /// value is not yet: its commands have finished on the GPU, and its queue
    /// value is still landing. Nothing held until its queue value is reached
    /// may be let go of yet.
    WritesSeenItsQueueValueLanding,
    /// No value it signals is reached yet.
    StillRunning,
}

/// What a test has the next read of whether a batch completed find.
#[cfg(all(test, target_os = "linux"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NextBatchCompletionReadUnderTest {
    /// The read fails, as on a lost device.
    Fails,
    /// The batch's queue value not reached, as a read made after a value it
    /// signals on a surface landed and before its queue value did finds it.
    FindsItsQueueValueNotReached,
    /// The batch's queue value not reached, as
    /// [`Self::FindsItsQueueValueNotReached`] finds it, read as submitted this
    /// long before the read rather than when it was handed to the queue, so
    /// the batch's age is the test's to set and not the wall clock's.
    FindsItsQueueValueNotReachedRunningFor(Duration),
    /// No value the batch signals reached, as a read of a batch still running
    /// finds it.
    FindsNoValueOfItReached,
}

impl GpuContext {
    /// What reading whether the batch named `name_of_the_batch`, whose queue
    /// submission is `submission`, handed to the queue at `submitted_at`, has
    /// completed finds; read without blocking. `a_write_is_seen_complete`
    /// reads whether a value it signals on a surface it writes is reached.
    ///
    /// The batch signals its queue's completion timeline and the completion
    /// timeline of each surface it writes in one submission, all after its
    /// commands, and a host can see those signals land in any order. A
    /// surface value reached proves the batch's commands have finished, so a
    /// batch found so is not taken for hung while its queue value lands; it
    /// does not prove its submission has completed, so nothing held until the
    /// queue value is reached is let go of on it.
    ///
    /// Refused naming the batch when a read fails, or when the GPU is taken
    /// for hung: a batch with no value of it reached
    /// [`Self::longest_a_wait_on_a_batchs_submission`] after its submit, and
    /// a batch with only a surface value reached twice that after its submit.
    /// The second bound exists because a surface's timeline can be signaled
    /// by more than this engine's submissions, as an external renderer
    /// signals the render target it draws; a value reached through such a
    /// signal while this batch is hung would otherwise hide the hang
    /// forever.
    pub(crate) fn whether_a_batch_completed(
        &self,
        submission: &GpuQueueSubmissionsSnapshot,
        submitted_at: Instant,
        a_write_is_seen_complete: impl FnOnce() -> Result<bool>,
        name_of_the_batch: impl Fn() -> String,
    ) -> Result<BatchCompletionRead> {
        #[cfg(all(test, target_os = "linux"))]
        let read_under_test = self.the_next_batch_completion_read.lock().take();
        #[cfg(all(test, target_os = "linux"))]
        if read_under_test == Some(NextBatchCompletionReadUnderTest::Fails) {
            return Err(Error::GpuError(format!(
                "reading whether {} completed failed: a test failed the read, as a lost device \
                 fails it",
                name_of_the_batch()
            )));
        }
        let queue_value_reached = self
            .device
            .every_queue_submission_in_snapshot_has_completed(submission)
            .map_err(|read_failure| {
                Error::GpuError(format!(
                    "reading whether {} completed failed: {read_failure}",
                    name_of_the_batch()
                ))
            })?;
        #[cfg(all(test, target_os = "linux"))]
        let queue_value_reached = queue_value_reached && read_under_test.is_none();
        if queue_value_reached {
            return Ok(BatchCompletionRead::Completed);
        }
        let a_write_is_seen_complete = a_write_is_seen_complete().map_err(|read_failure| {
            Error::GpuError(format!(
                "reading whether a write of {} completed failed: {read_failure}",
                name_of_the_batch()
            ))
        })?;
        #[cfg(all(test, target_os = "linux"))]
        let a_write_is_seen_complete = a_write_is_seen_complete
            && read_under_test != Some(NextBatchCompletionReadUnderTest::FindsNoValueOfItReached);
        let longest_a_wait = self.longest_a_wait_on_a_batchs_submission();
        let running_for = submitted_at.elapsed();
        #[cfg(all(test, target_os = "linux"))]
        let running_for = match read_under_test {
            Some(NextBatchCompletionReadUnderTest::FindsItsQueueValueNotReachedRunningFor(
                running_for_under_test,
            )) => running_for_under_test,
            _ => running_for,
        };
        if a_write_is_seen_complete {
            let longest_a_queue_value_lands = longest_a_wait.saturating_mul(2);
            if running_for >= longest_a_queue_value_lands {
                return Err(Error::GpuError(format!(
                    "{} had its writes seen complete and its queue value not reached \
                     {longest_a_queue_value_lands:?} after its submit; the GPU is taken for hung",
                    name_of_the_batch()
                )));
            }
            return Ok(BatchCompletionRead::WritesSeenItsQueueValueLanding);
        }
        if running_for >= longest_a_wait {
            return Err(Error::GpuError(format!(
                "{} had not completed {longest_a_wait:?} after its submit; the GPU is taken for \
                 hung",
                name_of_the_batch()
            )));
        }
        Ok(BatchCompletionRead::StillRunning)
    }

    /// Have the next read of whether a batch completed find `read`.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn have_the_next_batch_completion_read_find(
        &self,
        read: NextBatchCompletionReadUnderTest,
    ) {
        *self.the_next_batch_completion_read.lock() = Some(read);
    }
}
