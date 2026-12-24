// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The event beside a project's clock board that wakes its step coordinator:
//! a helper notifies it once it wrote progress on its loss-count board, which
//! wakes no one by itself, and the engine's own nodes notify it while the
//! coordinator waits.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
#[cfg(unix)]
use std::time::Instant;

use iceoryx2::port::listener::Listener;
use iceoryx2::port::notifier::Notifier;
use iceoryx2::prelude::*;
use iceoryx2::service::port_factory::event::PortFactory as EventPortFactory;

use crate::core::error::{Error, Result};

/// The event service each note of a project's step progress notifies.
pub(crate) type ProjectStepProgressEventService = EventPortFactory<ipc_threadsafe::Service>;

/// What notes step progress to the engine's step coordinator, as each helper
/// and the engine hold one.
pub struct ProjectStepProgressNotifier {
    notifier: Notifier<ipc_threadsafe::Service>,
    _step_progress_event_service: ProjectStepProgressEventService,
}

impl ProjectStepProgressNotifier {
    /// Notify through a notifier of `step_progress_event_service`.
    pub(crate) fn notifying(
        board_service_name: &str,
        step_progress_event_service: ProjectStepProgressEventService,
    ) -> Result<Self> {
        let notifier = step_progress_event_service
            .notifier_builder()
            .create()
            .map_err(|refusal| {
                Error::Runtime(format!(
                    "the event step progress on the project clock board '{board_service_name}' \
                     notifies refused a notifier: {refusal:?}"
                ))
            })?;
        Ok(Self {
            notifier,
            _step_progress_event_service: step_progress_event_service,
        })
    }

    /// Wake the step coordinator to read the step ledger. One that could not be
    /// woken reads it at its next recheck.
    pub fn note_step_progress(&self) {
        if let Err(refusal) = self.notifier.notify() {
            tracing::trace!("a step's progress woke no step coordinator: {refusal:?}");
        }
    }
}

/// How the engine's step coordinator waits for step progress noted in any
/// process of its project.
pub(crate) struct ProjectStepProgressWait {
    listener: Listener<ipc_threadsafe::Service>,
    #[cfg(unix)]
    file_descriptor: i32,
    /// Notifies for the engine's own nodes.
    notifier: ProjectStepProgressNotifier,
    /// Whether the coordinator waits now, so an engine node notes nothing
    /// through the event while none does.
    the_coordinator_waits: AtomicBool,
}

impl ProjectStepProgressWait {
    /// Wait on `listener`, waking for the engine's own nodes through `notifier`.
    pub(crate) fn listening(
        listener: Listener<ipc_threadsafe::Service>,
        notifier: ProjectStepProgressNotifier,
    ) -> Self {
        #[cfg(unix)]
        // SAFETY: the descriptor is the listener's own, and is waited on only
        // through this value, which holds the listener.
        let file_descriptor = unsafe { listener.file_descriptor().native_handle() };
        Self {
            listener,
            #[cfg(unix)]
            file_descriptor,
            notifier,
            the_coordinator_waits: AtomicBool::new(false),
        }
    }

    /// Wake the coordinator if it waits, once an engine node noted progress
    /// where the wait's `nothing_was_noted` reads it.
    pub(crate) fn wake_the_coordinator_if_it_waits(&self) {
        if self.the_coordinator_waits.load(Ordering::SeqCst) {
            self.notifier.note_step_progress();
        }
    }

    /// Wait up to `longest_wait` for step progress while `nothing_was_noted`
    /// holds. A helper's wake since the last wait ends this one at once; one it
    /// did not wait for is left to the next.
    pub(crate) fn wait_for_a_wake(
        &self,
        longest_wait: Duration,
        nothing_was_noted: impl Fn() -> bool,
    ) {
        self.the_coordinator_waits.store(true, Ordering::SeqCst);
        // Read once the flag is up, so a note either is read here or sees it.
        let woken = nothing_was_noted() && self.wait_until_readable(longest_wait);
        self.the_coordinator_waits.store(false, Ordering::SeqCst);
        if woken && let Err(refusal) = self.listener.try_wait(|_progress| {}) {
            tracing::trace!("taking the step progress noted failed: {refusal:?}");
        }
    }

    /// Wait on the listener itself, whose descriptor nothing else can wait on. The wake is taken
    /// by the wait, which leaves nothing for the caller to take.
    #[cfg(windows)]
    fn wait_until_readable(&self, longest_wait: Duration) -> bool {
        let mut woken = false;
        if let Err(refusal) = self
            .listener
            .timed_wait(|_progress| woken = true, longest_wait)
        {
            tracing::warn!("the wait for a step's progress failed: {refusal:?}");
            std::thread::sleep(longest_wait);
        }
        woken
    }

    #[cfg(unix)]
    fn wait_until_readable(&self, longest_wait: Duration) -> bool {
        let deadline = Instant::now() + longest_wait;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let mut poll_descriptor = libc::pollfd {
                fd: self.file_descriptor,
                events: libc::POLLIN,
                revents: 0,
            };
            // Rounded up, so a wait shorter than `poll` counts never spins.
            let timeout_ms = libc::c_int::try_from(left.as_nanos().div_ceil(1_000_000))
                .unwrap_or(libc::c_int::MAX);
            // SAFETY: one live descriptor, counted as one.
            match unsafe { libc::poll(&mut poll_descriptor, 1, timeout_ms) } {
                0 => return false,
                1.. => return true,
                _ => {
                    let refusal = std::io::Error::last_os_error();
                    if refusal.kind() != std::io::ErrorKind::Interrupted {
                        tracing::warn!("the wait for a step's progress failed: {refusal}");
                        std::thread::sleep(left);
                        return false;
                    }
                }
            }
        }
    }
}
