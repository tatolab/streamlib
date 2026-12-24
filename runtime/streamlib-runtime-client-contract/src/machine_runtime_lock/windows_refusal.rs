// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Refuses the machine runtime lock: Windows has none yet, so no runtime can become the machine's.

use std::io;

use super::{MachineRuntimeLock, MachineRuntimeLockHolder, MachineRuntimeLockRefusal};

/// Where the lock would live: never made, as Windows has nowhere yet.
pub(super) enum MachineRuntimeLockLocation {}

impl MachineRuntimeLockLocation {
    pub(super) fn for_this_build() -> Result<Self, MachineRuntimeLockRefusal> {
        Err(MachineRuntimeLockRefusal::CouldNotBeTaken {
            lock: "of this Windows machine".to_owned(),
            source: io::Error::new(
                io::ErrorKind::Unsupported,
                "running projects is not supported on Windows yet",
            ),
        })
    }
}

pub(super) fn take_the_machine_runtime_lock_at(
    location: &MachineRuntimeLockLocation,
) -> Result<MachineRuntimeLock, MachineRuntimeLockRefusal> {
    match *location {}
}

pub(super) fn holder_of_the_machine_runtime_lock_at(
    location: &MachineRuntimeLockLocation,
) -> Result<Option<MachineRuntimeLockHolder>, MachineRuntimeLockRefusal> {
    match *location {}
}
