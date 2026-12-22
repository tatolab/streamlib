// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One target of a graphics draw, resolved once: what it renders into, and what
//! it loads and stores.

use super::super::clear_value_of_the_wire::clear_value_of_the_wire;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestPassTarget, EscalateRequestTargetLoadOp, EscalateRequestTargetStoreOp,
};
use crate::core::context::pass_declaration::{ClearValue, LoadOp, StoreOp};
use crate::core::error::{Error, Result};

/// One target of a draw resolved once: the resource it renders into, by its
/// place in the list, the level and layer it renders into, and what it loads
/// and stores.
pub(super) struct TargetResolvedOnce {
    pub(super) resource: u32,
    pub(super) mip_level: u32,
    pub(super) array_layer: u32,
    pub(super) load: LoadOp,
    pub(super) store: StoreOp,
}

/// `target`, which renders into the list's resource it names, resolved once
/// with its load op `load`.
pub(super) fn target_resolved_once(
    target: &EscalateRequestPassTarget,
    load: LoadOp,
) -> TargetResolvedOnce {
    TargetResolvedOnce {
        resource: target.resource,
        mip_level: target.mip_level,
        array_layer: target.array_layer,
        load,
        store: target_store_op(target),
    }
}

/// The load op `target`, the draw's `role`, starts from: its clear value,
/// read as one of the aspect of `cleared_to_where_it_names_none`, else that
/// value.
pub(super) fn target_load_op(
    target: &EscalateRequestPassTarget,
    role: &str,
    cleared_to_where_it_names_none: ClearValue,
) -> Result<LoadOp> {
    match (target.load, &target.clear_value) {
        (EscalateRequestTargetLoadOp::Clear, None) => {
            Ok(LoadOp::Clear(cleared_to_where_it_names_none))
        }
        (EscalateRequestTargetLoadOp::Clear, Some(values)) => {
            let is_depth = matches!(cleared_to_where_it_names_none, ClearValue::Depth(_));
            clear_value_of_the_wire(values, is_depth)
                .map(LoadOp::Clear)
                .map_err(|wrong_count| Error::GpuError(format!("{role} {wrong_count}")))
        }
        (EscalateRequestTargetLoadOp::Load, None) => Ok(LoadOp::Load),
        (EscalateRequestTargetLoadOp::DontCare, None) => Ok(LoadOp::DontCare),
        (EscalateRequestTargetLoadOp::Load | EscalateRequestTargetLoadOp::DontCare, Some(_)) => {
            Err(Error::GpuError(format!(
                "{role} names a clear value and is not cleared; only a target whose load is \
                 `clear` takes one"
            )))
        }
    }
}

/// The store op `target` names.
fn target_store_op(target: &EscalateRequestPassTarget) -> StoreOp {
    match target.store {
        EscalateRequestTargetStoreOp::Store => StoreOp::Store,
        EscalateRequestTargetStoreOp::Discard => StoreOp::Discard,
    }
}
