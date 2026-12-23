// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A tick's hold on what it changes of its program before it is submitted:
//! the extent it moves the program to and the textures it puts under the
//! node's lists' names, kept once the tick is submitted and undone where it
//! is not.

use super::super::handle_lifecycle::{EscalateHandleRegistry, release_each_handle_let_go_of};
use super::frame_program_resolved::FrameProgramResolved;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestExtent;
use crate::core::context::{GpuContextLimitedAccess, ReplacedByOneTick};
use crate::core::error::Result;

/// One tick of a program, not yet submitted: the program it runs, each name
/// it put textures under for the node's lists with what that name held
/// before, and the extent the program followed before it. Marked submitted
/// once, where its submission is queued, which lets go of what it replaced.
/// One answered ahead of its submission is never undone: it keeps what it
/// holds from then on, and lets go of what it replaced at the latest as it
/// ends. Dropped before either, on every way out, a panic included, it leaves
/// the program as the last accepted tick left it: each name holds what it held
/// before, what the tick allocated is let go of, and the program follows its
/// extent back.
pub(super) struct TickInFlight<'tick> {
    sandbox: &'tick GpuContextLimitedAccess,
    registry: &'tick EscalateHandleRegistry,
    pub(super) resolved: &'tick mut FrameProgramResolved,
    /// Each name the tick put textures under for the node's lists, with what
    /// it held before, which resolving its resources fills.
    pub(super) replaced: ReplacedByOneTick,
    /// The extent the program followed before the tick moved it; `None`
    /// where the tick moved none.
    extent_before_the_tick: Option<EscalateRequestExtent>,
    /// Whether the tick was answered ahead of its submission.
    answered: bool,
    submitted: bool,
}

impl<'tick> TickInFlight<'tick> {
    /// The tick of `resolved` following `extent_to_follow`, where it names
    /// one; refused, the program left as it was, as
    /// [`FrameProgramResolved::follow_the_extent`] refuses it.
    pub(super) fn following(
        sandbox: &'tick GpuContextLimitedAccess,
        registry: &'tick EscalateHandleRegistry,
        resolved: &'tick mut FrameProgramResolved,
        extent_to_follow: Option<EscalateRequestExtent>,
    ) -> Result<Self> {
        let extent_before = resolved.extent;
        let moved = match extent_to_follow {
            Some(extent) => resolved.follow_the_extent(extent)?,
            None => false,
        };
        Ok(Self {
            sandbox,
            registry,
            resolved,
            replaced: ReplacedByOneTick::default(),
            extent_before_the_tick: extent_before.filter(|_| moved),
            answered: false,
            submitted: false,
        })
    }

    /// Mark the tick answered ahead of its submission: the program stays as
    /// the tick left it, whatever becomes of the submission.
    pub(super) fn answered(&mut self) {
        self.answered = true;
    }

    /// Mark the tick submitted, its submission queued: the extent it moved
    /// to is kept, and what it replaced let go of.
    pub(super) fn submitted(&mut self) {
        self.submitted = true;
        let let_go_of = self
            .registry
            .locked_one_off_acquisitions_held_for_the_helper()
            .let_go_of_what_a_tick_replaced(std::mem::take(&mut self.replaced));
        release_each_handle_let_go_of(self.sandbox, let_go_of);
    }
}

impl Drop for TickInFlight<'_> {
    fn drop(&mut self) {
        if self.submitted {
            return;
        }
        if self.answered {
            self.submitted();
            return;
        }
        let let_go_of = self
            .registry
            .locked_one_off_acquisitions_held_for_the_helper()
            .put_back_what_a_tick_replaced(std::mem::take(&mut self.replaced));
        release_each_handle_let_go_of(self.sandbox, let_go_of);
        if let Some(extent) = self.extent_before_the_tick
            && let Err(refusal) = self.resolved.follow_the_extent(extent)
        {
            tracing::warn!(%refusal, "a tick not submitted cannot have its program follow its extent back");
        }
    }
}
