// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The steps a helper takes toward the parent and the device over one tensor
//! it rewrites, named so a test can read their order and whether each held
//! the interpreter: its writes ordered on the device, the end of its rewrite
//! ordered, its release handed to the parent. Kept, by the tensor's surface
//! id, past the handle and the memory that took them; recorded only in a test
//! build.

#[cfg(test)]
use std::collections::HashMap;
#[cfg(test)]
use std::sync::LazyLock;

#[cfg(test)]
use parking_lot::Mutex;

/// The tensor's writes, taken through a writable capsule, ordered on the
/// device ahead of whatever reads the tensor next.
#[cfg(target_os = "linux")]
pub(crate) const THE_TENSORS_WRITES_ORDERED: &str = "the tensor's writes ordered";

/// The parent asked to end the tensor's rewrite.
#[cfg(target_os = "linux")]
pub(crate) const THE_REWRITES_END_ORDERED: &str = "the rewrite's end ordered";

/// The tensor's release handed to the parent.
pub(crate) const THE_RELEASE_HANDED_TO_THE_PARENT: &str = "the release handed to the parent";

/// One step, and whether the thread taking it was attached to the
/// interpreter, keeping every other Python thread from running.
#[cfg(test)]
#[cfg_attr(
    target_os = "macos",
    expect(dead_code, reason = "only the Linux tests read the steps back")
)]
struct StepTaken {
    step: &'static str,
    while_attached_to_the_interpreter: bool,
}

#[cfg(test)]
static STEPS_TAKEN_BY_SURFACE_ID: LazyLock<Mutex<HashMap<String, Vec<StepTaken>>>> =
    LazyLock::new(Default::default);

/// Note `step` taken over the tensor `surface_id`.
pub(crate) fn note_a_step_taken(surface_id: &str, step: &'static str) {
    #[cfg(test)]
    STEPS_TAKEN_BY_SURFACE_ID
        .lock()
        .entry(surface_id.to_string())
        .or_default()
        .push(StepTaken {
            step,
            // SAFETY: the call reads the thread's own state, and answers null
            // for a thread attached to no interpreter.
            while_attached_to_the_interpreter: unsafe {
                !pyo3::ffi::PyThreadState_GetDict().is_null()
            },
        });
    #[cfg(not(test))]
    let _ = (surface_id, step);
}

/// Each step taken over the tensor `surface_id`, in order.
#[cfg(all(test, target_os = "linux"))]
pub(crate) fn steps_taken_over(surface_id: &str) -> Vec<&'static str> {
    steps_taken_over_where(surface_id, |_| true)
}

/// Each step taken over the tensor `surface_id` by a thread attached to the
/// interpreter, in order.
#[cfg(all(test, target_os = "linux"))]
pub(crate) fn steps_taken_attached_to_the_interpreter_over(surface_id: &str) -> Vec<&'static str> {
    steps_taken_over_where(surface_id, |taken| taken.while_attached_to_the_interpreter)
}

#[cfg(all(test, target_os = "linux"))]
fn steps_taken_over_where(
    surface_id: &str,
    counts: impl Fn(&StepTaken) -> bool,
) -> Vec<&'static str> {
    STEPS_TAKEN_BY_SURFACE_ID
        .lock()
        .get(surface_id)
        .into_iter()
        .flatten()
        .filter(|taken| counts(taken))
        .map(|taken| taken.step)
        .collect()
}
