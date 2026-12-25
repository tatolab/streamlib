// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The two channels between the engine and one helper process, and how the helper is given its
//! end of each.

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
pub(crate) use unix::{
    EscalateTransport, HelperProcessStream, shut_down_both_ways,
    wait_until_the_helper_opens_its_end,
};
#[cfg(windows)]
pub(crate) use windows::{
    EscalateTransport, HelperProcessStream, shut_down_both_ways,
    wait_until_the_helper_opens_its_end,
};

/// The parent's halves of an [`EscalateTransport`].
pub(crate) struct EscalateTransportParentEnds {
    /// Lifecycle commands, log records and the helper's Python escalates.
    pub bridge: HelperProcessStream,
    /// Escalate requests from the helper's native code.
    pub native_escalate: HelperProcessStream,
}
