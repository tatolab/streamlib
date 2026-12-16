// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Work a test has the next tick on its own thread run between resolving its
//! resources and declaring its passes, and the handle id an escalate holding
//! textures for the node's lists last held: thread-local, since the work
//! holds what the test's thread alone may.

use std::cell::RefCell;

thread_local! {
    static BETWEEN_RESOLUTION_AND_THE_PASSES: RefCell<Option<Box<dyn FnOnce()>>> =
        RefCell::new(None);
    static THE_HANDLE_ID_LAST_HELD_FOR_THE_LISTS: RefCell<Option<String>> =
        const { RefCell::new(None) };
}

/// Have the next tick on this thread run `work` once its resources are
/// resolved, before it declares its passes.
pub(in super::super) fn between_the_next_resolution_and_its_passes(work: impl FnOnce() + 'static) {
    BETWEEN_RESOLUTION_AND_THE_PASSES.with(|between| *between.borrow_mut() = Some(Box::new(work)));
}

/// Run what [`between_the_next_resolution_and_its_passes`] set, once.
pub(super) fn run_what_is_to_run_between_resolution_and_the_passes() {
    if let Some(work) =
        BETWEEN_RESOLUTION_AND_THE_PASSES.with(|between| between.borrow_mut().take())
    {
        work();
    }
}

/// Note `handle_id`, the current texture an escalate holding textures for
/// the node's lists held.
pub(super) fn note_the_handle_id_held_for_the_lists(handle_id: &str) {
    THE_HANDLE_ID_LAST_HELD_FOR_THE_LISTS
        .with(|last| *last.borrow_mut() = Some(handle_id.to_owned()));
}

/// The handle id [`note_the_handle_id_held_for_the_lists`] last noted.
pub(in super::super) fn the_handle_id_last_held_for_the_lists() -> Option<String> {
    THE_HANDLE_ID_LAST_HELD_FOR_THE_LISTS.with(|last| last.borrow().clone())
}
