// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Letting go of the textures the engine holds for a helper's pass lists and
//! frame programs, and of the registrations of each handle the registry let
//! go of.

use crate::core::context::GpuContextLimitedAccess;

use super::{
    EscalateHandleRegistry, RegisteredHandle, release_surface_share_and_parent_caches_for_handle,
};

/// Give up the registrations of each handle of `let_go_of`, which the
/// registry let go of, as an explicit release gives them up; each texture
/// stays held by any submission still reading it until that completes.
pub(crate) fn release_each_handle_let_go_of(
    sandbox: &GpuContextLimitedAccess,
    let_go_of: impl IntoIterator<Item = (String, RegisteredHandle)>,
) {
    for (handle_id, registered_handle) in let_go_of {
        release_surface_share_and_parent_caches_for_handle(sandbox, &handle_id, &registered_handle);
    }
}

/// Let go of the textures the engine holds for the node's pass lists and
/// frame programs under each of `names`, and give up their registrations.
pub(crate) fn let_go_of_what_the_pass_lists_hold_under<'name>(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    names: impl IntoIterator<Item = &'name str>,
) {
    let let_go_of: Vec<_> = {
        let mut held_for_the_helper = registry.locked_one_off_acquisitions_held_for_the_helper();
        names
            .into_iter()
            .flat_map(|name| held_for_the_helper.let_go_of_what_its_pass_lists_hold_under(name))
            .collect()
    };
    release_each_handle_let_go_of(sandbox, let_go_of);
}
