// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What releasing a handle the registry let go of owes outside it: the
//! surface-share service's release and the parent's own caches.

use super::RegisteredHandle;
use crate::core::context::GpuContextLimitedAccess;

/// The cleanup a registry eviction owes outside the registry, shared by the
/// explicit `release_handle` op and bridge teardown so a crashed helper's
/// acquires release exactly what an explicit release would (#1901).
pub(crate) fn release_surface_share_and_parent_caches_for_handle(
    sandbox: &GpuContextLimitedAccess,
    handle_id: &str,
    removed_handle: &RegisteredHandle,
) {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if let RegisteredHandle::TransientOfTheProject { handle_id } = removed_handle {
        if let Some(unheld) = sandbox
            .host_inner()
            .transient_textures()
            .let_go_for_a_node(handle_id)
        {
            sandbox.unregister_texture(handle_id);
            drop(unheld);
        }
        return;
    }
    release_surface_share_surface(sandbox, handle_id, removed_handle);
    // Texture and image acquires also entered the parent's same-process
    // texture cache; `unregister_texture` removes that entry and tears
    // down the surface's export stagings with it. Scoped to
    // texture-backed handles so a pixel buffer release keeps its staging
    // lifetime unchanged; a storage buffer's stagings go with it below.
    if removed_handle.is_texture_backed() {
        sandbox.unregister_texture(handle_id);
    }
    if removed_handle.is_pixel_buffer() {
        sandbox
            .host_inner()
            .forget_pixel_buffer_looked_up_through_the_surface_store(handle_id);
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if removed_handle.is_buffer_backed() {
        sandbox
            .host_inner()
            .unregister_buffer_from_the_parent_wide_map(handle_id);
    }
}

/// Best-effort surface-share release paired with registry eviction, for the
/// handles [`RegisteredHandle::owes_a_surface_share_release`] names.
///
/// The registry drop alone releases the host's strong refcount on the
/// underlying resource, but the surface-share service still holds the
/// surface's handle until `release`. Errors are logged, not returned — the
/// subprocess is not waiting on the service at this point.
#[allow(
    unused_variables,
    reason = "only the Linux and macOS builds release through the surface-share service"
)]
fn release_surface_share_surface(
    sandbox: &GpuContextLimitedAccess,
    handle_id: &str,
    removed_handle: &RegisteredHandle,
) {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if removed_handle.owes_a_surface_share_release()
        && let Some(store) = sandbox.surface_store()
        && let Err(e) = store.release(handle_id)
    {
        tracing::debug!(
            "[escalate] surface-share service release for '{}' returned error: {}",
            handle_id,
            e
        );
    }
}
