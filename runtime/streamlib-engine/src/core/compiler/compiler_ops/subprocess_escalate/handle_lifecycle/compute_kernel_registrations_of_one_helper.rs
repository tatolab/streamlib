// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How many registrations of each compute kernel one helper holds, and which
//! hold of the kernel they are.

use std::collections::HashMap;

/// Which hold of a compute kernel a helper's registrations of it are: a
/// kernel let go of by its last registration and registered again is held
/// again, as another, which whatever was resolved against the first tells
/// apart from it by number alone.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ComputeKernelHold(u64);

impl ComputeKernelHold {
    /// The hold after this one.
    fn next(self) -> Self {
        Self(self.0 + 1)
    }
}

/// The registrations of one compute kernel a helper holds, and the hold
/// they make.
struct ComputeKernelRegistrationsHeld {
    registrations: usize,
    hold: ComputeKernelHold,
}

/// The registrations of each compute kernel one helper holds and has not
/// released.
#[derive(Default)]
pub(crate) struct ComputeKernelRegistrationsOfOneHelper {
    by_kernel_id: HashMap<String, ComputeKernelRegistrationsHeld>,
    next_hold: ComputeKernelHold,
}

impl ComputeKernelRegistrationsOfOneHelper {
    /// Hold one more registration of `kernel_id`, a new hold where the
    /// helper held none.
    pub(crate) fn hold_one_more(&mut self, kernel_id: &str) {
        let next_hold = &mut self.next_hold;
        self.by_kernel_id
            .entry(kernel_id.to_string())
            .or_insert_with(|| {
                let hold = *next_hold;
                *next_hold = hold.next();
                ComputeKernelRegistrationsHeld {
                    registrations: 0,
                    hold,
                }
            })
            .registrations += 1;
    }

    /// Stop holding one registration of `kernel_id`, answering whether the
    /// helper held one; its last ends the hold.
    pub(crate) fn forget_one(&mut self, kernel_id: &str) -> bool {
        let Some(held) = self.by_kernel_id.get_mut(kernel_id) else {
            return false;
        };
        held.registrations -= 1;
        if held.registrations == 0 {
            self.by_kernel_id.remove(kernel_id);
        }
        true
    }

    /// Every registration held, by kernel id, each hold ended.
    pub(crate) fn take_every_registration(&mut self) -> HashMap<String, usize> {
        self.by_kernel_id
            .drain()
            .map(|(kernel_id, held)| (kernel_id, held.registrations))
            .collect()
    }

    /// The hold the helper's registrations of `kernel_id` make; `None` where
    /// it holds none.
    pub(crate) fn hold_of(&self, kernel_id: &str) -> Option<ComputeKernelHold> {
        self.by_kernel_id.get(kernel_id).map(|held| held.hold)
    }
}
