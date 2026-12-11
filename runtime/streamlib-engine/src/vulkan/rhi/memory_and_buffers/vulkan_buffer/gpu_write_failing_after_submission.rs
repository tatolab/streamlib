// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The buffers whose next GPU write fails after submission, by handle, so
//! tests running beside each other never fail one another's writes.

use std::collections::HashSet;
use std::sync::Mutex;

use vulkanalia::vk::{self, Handle};

static ARMED: Mutex<Option<HashSet<u64>>> = Mutex::new(None);

pub(super) fn arm_for(buffer: vk::Buffer) {
    let mut armed = ARMED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    armed
        .get_or_insert_with(HashSet::new)
        .insert(buffer.as_raw());
}

/// Whether `buffer` was armed, disarming it.
pub(super) fn taken_for(buffer: vk::Buffer) -> bool {
    let mut armed = ARMED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    armed
        .as_mut()
        .is_some_and(|armed| armed.remove(&buffer.as_raw()))
}
