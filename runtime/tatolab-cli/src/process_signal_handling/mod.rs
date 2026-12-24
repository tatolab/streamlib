// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Every stop `tatolab` handles: the ones that end `dev`'s following, and the interrupt that ends
//! a `logs` read.

use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
pub(crate) use unix::{end_the_read_on_interrupt, listen_for_the_stops_that_end_a_following_verb};
#[cfg(windows)]
pub(crate) use windows::{
    end_the_read_on_interrupt, listen_for_the_stops_that_end_a_following_verb,
};

/// Set by an interrupt while `logs` reads the disk, so Ctrl-C ends the read — a `--follow` above
/// all — with exit 0 rather than killing the process mid-line.
static INTERRUPT_DELIVERED_DURING_THE_READ: AtomicBool = AtomicBool::new(false);

/// Whether an interrupt has arrived since [`end_the_read_on_interrupt`] routed it.
pub(crate) fn an_interrupt_was_delivered_during_the_read() -> bool {
    INTERRUPT_DELIVERED_DURING_THE_READ.load(Ordering::SeqCst)
}
