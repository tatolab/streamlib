// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A PipeWire thread loop stopped as soon as the work on it is done is woken to stop, however its
//! thread's start falls against the stop: the probe starts a loop, connects, disconnects and stops
//! it, which is the narrowest that window gets.

use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use super::pipewire_runtime_library::PipeWireLibraryEntryPoints;
use crate::core::test_support::rig_only_capability_skip::{
    RigOnlyCapability, skip_because_this_machine_lacks_naming_the_refusal,
};

/// Threads probing the daemon at once, and the probes each makes.
const THREADS_PROBING_AT_ONCE: usize = 16;
const PROBES_PER_THREAD: usize = 30;

/// Longest every probe may take; a probe whose stop hangs never ends.
const EVERY_PROBE_ENDS_WITHIN: Duration = Duration::from_secs(120);

#[test]
fn many_probes_of_the_daemon_at_once_each_stop_their_thread_loop() {
    let entry_points = match PipeWireLibraryEntryPoints::loaded_once_per_process() {
        Ok(entry_points) => entry_points,
        Err(refusal) => {
            skip_because_this_machine_lacks_naming_the_refusal(
                RigOnlyCapability::AudioDevice,
                refusal,
            );
            return;
        }
    };
    let gave_up_at = Instant::now() + EVERY_PROBE_ENDS_WITHIN;
    let (first_probe_tx, first_probe_rx) = mpsc::channel();
    let first_probing = Arc::clone(entry_points);
    std::thread::spawn(move || {
        let _ = first_probe_tx.send(first_probing.daemon_answers());
    });
    let first_probe = first_probe_rx
        .recv_timeout(gave_up_at.saturating_duration_since(Instant::now()))
        .unwrap_or_else(|_| {
            panic!(
                "the first probe did not end within {EVERY_PROBE_ENDS_WITHIN:?}; a thread loop's \
                 stop never returned"
            )
        });
    if let Err(refusal) = first_probe {
        skip_because_this_machine_lacks_naming_the_refusal(RigOnlyCapability::AudioDevice, refusal);
        return;
    }

    let (finished_tx, finished_rx) = mpsc::channel();
    for _ in 0..THREADS_PROBING_AT_ONCE {
        let entry_points = Arc::clone(entry_points);
        let finished_tx = finished_tx.clone();
        std::thread::spawn(move || {
            for _ in 0..PROBES_PER_THREAD {
                let _ = entry_points.daemon_answers();
            }
            let _ = finished_tx.send(());
        });
    }
    for finished in 0..THREADS_PROBING_AT_ONCE {
        finished_rx
            .recv_timeout(gave_up_at.saturating_duration_since(Instant::now()))
            .unwrap_or_else(|_| {
                panic!(
                    "{finished} of {THREADS_PROBING_AT_ONCE} threads finished their probes within \
                     {EVERY_PROBE_ENDS_WITHIN:?}; a thread loop's stop never returned"
                )
            });
    }
}
