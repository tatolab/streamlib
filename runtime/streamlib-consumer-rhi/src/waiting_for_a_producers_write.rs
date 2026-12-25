// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How a reader on a device of its own waits for the GPU to finish the write
//! of the frame it is about to read.

use std::time::Duration;

/// Longest a reader waits for the GPU to finish the write of the frame it is
/// about to read. Reaching it means the producer's queue is wedged, not that
/// the write is slow; the engine bounds its own wait for a batch's submission
/// by the same span, so a reader never gives up on work the engine still waits
/// for.
pub const LONGEST_A_READ_WAITS_FOR_ITS_PRODUCERS_WRITE: Duration = Duration::from_secs(60);

/// Wait, at most `longest_wait` — [`LONGEST_A_READ_WAITS_FOR_ITS_PRODUCERS_WRITE`]
/// unless the reader names its own — for `produce_done`, the surface's
/// `produce_done` timeline imported onto the reader's device, to reach
/// `produce_done_value`, the value the frame's write signals once the GPU has
/// done it.
///
/// A value of 0 names no write still in flight and waits on nothing. A value
/// named for a surface imported with no `produce_done` timeline is refused:
/// the reader cannot tell when the write is done, and reading it would read an
/// undrawn picture. A timeline standing at its last value is refused too: the GPU
/// driver moves it there once a process that signals it has ended without letting
/// go of it, so it says nothing about the write.
pub fn wait_for_the_producers_write_at_most(
    produce_done: Option<&crate::ConsumerVulkanTimelineSemaphore>,
    produce_done_value: u64,
    longest_wait: Duration,
) -> crate::Result<()> {
    if produce_done_value == 0 {
        return Ok(());
    }
    let Some(produce_done) = produce_done else {
        return Err(crate::ConsumerRhiError::Configuration(format!(
            "the frame names produce_done value {produce_done_value}, but its surface was \
             imported with no produce_done timeline to wait on"
        )));
    };
    produce_done
        .wait(produce_done_value, longest_wait.as_nanos() as u64)
        .map_err(|wait_failure| {
            let what_the_wait_answered = match wait_failure {
                crate::ConsumerRhiError::Gpu(answered)
                | crate::ConsumerRhiError::GpuOutOfResourcesForNow(answered)
                | crate::ConsumerRhiError::Configuration(answered) => answered,
            };
            crate::ConsumerRhiError::Gpu(format!(
                "the wait for the write the frame names failed or ran past {longest_wait:?}: its \
                 produce_done timeline did not reach {produce_done_value} ({what_the_wait_answered})"
            ))
        })?;
    if produce_done.current_value()? == u64::MAX {
        return Err(crate::ConsumerRhiError::Gpu(format!(
            "the program drawing the frame ended before it was known to be drawn: its \
             produce_done timeline passed {produce_done_value} only because that program is gone"
        )));
    }
    Ok(())
}
