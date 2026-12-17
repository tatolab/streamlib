// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The steps a helper takes toward the parent and the device over one tensor
//! it rewrites, named so a test can read their order: its writes ordered on
//! the device, the end of its rewrite ordered, its release handed to the
//! parent. Kept, by the tensor's surface id, past the handle and the memory
//! that took them; recorded only in a test build.

/// The tensor's writes, taken through a writable capsule, ordered on the
/// device ahead of whatever reads the tensor next.
pub(crate) const THE_TENSORS_WRITES_ORDERED: &str = "the tensor's writes ordered";

/// The parent asked to end the tensor's rewrite.
pub(crate) const THE_REWRITES_END_ORDERED: &str = "the rewrite's end ordered";

/// The tensor's release handed to the parent.
pub(crate) const THE_RELEASE_HANDED_TO_THE_PARENT: &str = "the release handed to the parent";

#[cfg(test)]
static STEPS_TAKEN_BY_SURFACE_ID: std::sync::LazyLock<
    parking_lot::Mutex<std::collections::HashMap<String, Vec<&'static str>>>,
> = std::sync::LazyLock::new(Default::default);

/// Note `step` taken over the tensor `surface_id`.
pub(crate) fn note_a_step_taken(surface_id: &str, step: &'static str) {
    #[cfg(test)]
    STEPS_TAKEN_BY_SURFACE_ID
        .lock()
        .entry(surface_id.to_string())
        .or_default()
        .push(step);
    #[cfg(not(test))]
    let _ = (surface_id, step);
}

/// Each step taken over the tensor `surface_id`, in order.
#[cfg(test)]
pub(crate) fn steps_taken_over(surface_id: &str) -> Vec<&'static str> {
    STEPS_TAKEN_BY_SURFACE_ID
        .lock()
        .get(surface_id)
        .cloned()
        .unwrap_or_default()
}
