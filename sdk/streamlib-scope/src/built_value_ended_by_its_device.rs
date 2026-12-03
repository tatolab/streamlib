// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A value whose device stops serving it after its build landed, such as a camera unplugged while
//! it captures: what the build opened holds the end of the value, and ending it fails the value as
//! a refusal by its device, so its node shows its device's kind and the worker builds it again
//! with the doubling waits a build its device refused is built again with.

use std::sync::Weak;
use std::time::Instant;

use super::sync::Thread;
use super::{
    BuildFailure, BuildNumber, DeviceRefusal, LastBuild, READING, Reading, ScopeAcrossThreads,
    ScopeSlots, SlotRole, lock,
};

/// The build the worker runs on this thread, which the value it returns is ended through.
pub(crate) struct BuildRunning {
    pub(crate) scope: Weak<ScopeAcrossThreads>,
    pub(crate) index: usize,
    pub(crate) number: BuildNumber,
    pub(crate) worker: Thread,
}

/// The end of the value one build of a computed value returns, held by what the build opened to
/// end the value once its device stops serving it. It keeps nothing of the scope alive, ends only
/// the value that build returned, and ends nothing once that value is replaced, ended or its
/// scope closes.
pub struct EndOfABuiltValue {
    scope: Weak<ScopeAcrossThreads>,
    index: usize,
    number: BuildNumber,
    worker: Thread,
}

impl std::fmt::Debug for EndOfABuiltValue {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("EndOfABuiltValue")
            .field("slot", &self.index)
            .field("build", &self.number.0)
            .finish_non_exhaustive()
    }
}

/// The end of the value the build running on this thread returns; `None` outside a build.
#[must_use]
pub fn the_end_of_the_value_this_build_returns() -> Option<EndOfABuiltValue> {
    READING.with(|reading| match &*reading.borrow() {
        Some(Reading::Build { running, .. }) => Some(EndOfABuiltValue {
            scope: running.scope.clone(),
            index: running.index,
            number: running.number,
            worker: running.worker.clone(),
        }),
        Some(Reading::Frame { .. }) | None => None,
    })
}

impl EndOfABuiltValue {
    /// End the value, its device having stopped serving it for `refusal`'s reason, from any
    /// thread: its node shows the refusal as its latest build's, the previous value keeps serving
    /// frames, and the worker builds it again after the doubling wait. Whether it ended the value:
    /// not a value its build never returned, one already replaced or ended, or one of a closed
    /// scope.
    pub fn ended_by_its_device(&self, refusal: DeviceRefusal) -> bool {
        let Some(scope) = self.scope.upgrade() else {
            return false;
        };
        let mut slots = lock(&scope.slots);
        if slots.closing || !slots.end_the_value_built_by(self.index, self.number, refusal) {
            return false;
        }
        let report = slots.take_a_report_of_the_builds();
        drop(slots);
        scope.publish(report);
        self.worker.unpark();
        true
    }
}

impl ScopeSlots {
    /// Fail the value of slot `index` as refused by its device for `refusal`, if build `number`
    /// built the value it holds; whether it did.
    fn end_the_value_built_by(
        &mut self,
        index: usize,
        number: BuildNumber,
        refusal: DeviceRefusal,
    ) -> bool {
        let SlotRole::Computed {
            last_build,
            built_again,
            value_built_by,
            ..
        } = &mut self.slots[index].role
        else {
            unreachable!("only a computed slot's build ends its value")
        };
        if *value_built_by != Some(number) {
            return false;
        }
        *value_built_by = None;
        *last_build = LastBuild::Failed {
            builds: last_build.builds(),
            why: BuildFailure::DeviceRefused(refusal),
        };
        built_again.after_its_device_refused(Instant::now());
        true
    }
}
