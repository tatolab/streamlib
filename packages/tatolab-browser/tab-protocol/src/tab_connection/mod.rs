// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The byte channel between a node and the browser host, one per tab, and the
//! descriptors a message on it carries: a Unix socket with `SCM_RIGHTS`, or a
//! Windows named pipe, whose messages carry none.

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
use unix as this_platform;
#[cfg(windows)]
use windows as this_platform;

#[cfg(any(test, feature = "test-support"))]
pub use this_platform::a_pair_of_tab_connections;
pub use this_platform::{
    DescriptorAMessageBrought, DescriptorLentToAMessage, TabConnection, TabConnectionListener,
    connect_to_the_browser_host,
};
pub(crate) use this_platform::{
    receive_with_descriptors, send_with_descriptors, shut_down_both_ways,
};
