// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! An input written after a node's body declared its scope but before the scope starts, which
//! every computed value is first built reading.

use std::sync::Arc;

use crate::read_refusal::{Refusal, refuse};
use crate::{Input, ScopeBeingDeclared};

impl ScopeBeingDeclared {
    /// Write `value` to `input` before the scope starts, so every computed value is first built
    /// reading it, as though `input` had been declared holding it. Refused for a handle of
    /// another scope.
    pub fn write_before_it_starts<T: Send + Sync + 'static>(&mut self, input: Input<T>, value: T) {
        if input.slot.scope_id != self.scope_id {
            refuse(Refusal::HandleOfAnotherScope);
        }
        self.slots[input.slot.slot].value = Some(Arc::new(value));
    }
}
