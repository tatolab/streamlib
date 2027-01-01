// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Where a listener is turned on for, kept from one run to the next in a file its owner alone reads.

use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::Path;

use serde::Serialize;
use serde::de::DeserializeOwned;
use streamlib_runtime_client_contract::owner_only_file_written_whole::write_an_owner_only_file_whole;

/// What the file at `path` keeps, when there is one that reads. One that does not is warned of,
/// `and_so` saying what comes of it.
pub(super) fn what_is_kept_in<Kept: DeserializeOwned>(path: &Path, and_so: &str) -> Option<Kept> {
    let kept = match std::fs::read(path) {
        Err(failure) if failure.kind() == std::io::ErrorKind::NotFound => return None,
        read => read.and_then(|kept| serde_json::from_slice(&kept).map_err(std::io::Error::from)),
    };
    kept.inspect_err(|failure| {
        tracing::warn!("{} does not read, so {and_so}: {failure}", path.display());
    })
    .ok()
}

/// Keep `settings` in the file at `path`, whole or not at all.
pub(super) fn keep_in(path: &Path, settings: &impl Serialize) -> std::io::Result<()> {
    let settings = serde_json::to_vec_pretty(settings)?;
    write_an_owner_only_file_whole(path, &settings)
}

/// Where a listener on `port` listens: this machine alone, or every network it is on.
pub(super) fn the_address_listened_on(port: u16, from_other_machines: bool) -> SocketAddrV4 {
    let from = if from_other_machines {
        Ipv4Addr::UNSPECIFIED
    } else {
        Ipv4Addr::LOCALHOST
    };
    SocketAddrV4::new(from, port)
}
