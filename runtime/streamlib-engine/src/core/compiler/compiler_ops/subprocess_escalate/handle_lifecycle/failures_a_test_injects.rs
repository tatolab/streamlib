// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Failures a test has the helper's registry inject: an escalate holding
//! textures for the node's pass lists failing once it holds them, and a
//! tick failing once its submission is queued.

use super::EscalateHandleRegistry;

impl EscalateHandleRegistry {
    /// Have the next escalate holding textures for the node's pass lists
    /// fail once it holds them.
    pub(crate) fn fail_the_next_escalate_holding_textures_for_the_pass_lists_once_they_are_held(
        &self,
    ) {
        self.fail_the_escalate_holding_textures_for_the_pass_lists_once_they_are_held(1);
    }

    /// Have the `which`th escalate holding textures for the node's pass lists
    /// from now, the first at 1, fail once it holds them.
    pub(crate) fn fail_the_escalate_holding_textures_for_the_pass_lists_once_they_are_held(
        &self,
        which: usize,
    ) {
        self.the_escalate_holding_textures_for_the_pass_lists_that_fails_once_they_are_held
            .store(which, std::sync::atomic::Ordering::SeqCst);
    }

    /// Refused once, by the escalate
    /// [`Self::fail_the_escalate_holding_textures_for_the_pass_lists_once_they_are_held`]
    /// names.
    pub(crate) fn refuse_if_this_escalate_holding_textures_for_the_pass_lists_is_to_fail(
        &self,
    ) -> crate::core::error::Result<()> {
        let counted_down = self
            .the_escalate_holding_textures_for_the_pass_lists_that_fails_once_they_are_held
            .try_update(
                std::sync::atomic::Ordering::SeqCst,
                std::sync::atomic::Ordering::SeqCst,
                |which| which.checked_sub(1),
            );
        if counted_down == Ok(1) {
            return Err(crate::core::error::Error::GpuError(
                "the escalate holding textures for the pass lists failed once it held them"
                    .to_string(),
            ));
        }
        Ok(())
    }

    /// Have the next tick of the helper's lists fail once its submission is
    /// queued.
    pub(crate) fn fail_the_next_tick_once_submitted(&self) {
        self.the_next_tick_fails_once_submitted
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// Refused once, after [`Self::fail_the_next_tick_once_submitted`].
    pub(crate) fn refuse_if_this_tick_is_to_fail_once_submitted(
        &self,
    ) -> crate::core::error::Result<()> {
        if self
            .the_next_tick_fails_once_submitted
            .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            return Err(crate::core::error::Error::GpuError(
                "the tick failed once it was submitted".to_string(),
            ));
        }
        Ok(())
    }
}
