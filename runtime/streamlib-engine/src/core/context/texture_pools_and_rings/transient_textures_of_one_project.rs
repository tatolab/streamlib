// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The transients the nodes of one project share: those every frame draws
//! whole before anything reads them. A list leaves nothing in one a later list
//! reads, and one list's passes all run before the next's, so the nodes of a
//! project draw through one set of textures whichever order they run in.

use parking_lot::Mutex;

use super::one_off_acquisitions_held_for_one_node::OneOffAcquisitionShape;
use super::texture_pool::PooledTextureHandle;
use crate::core::error::Result;

/// One transient's texture, registered under `handle_id`, with how many
/// nodes hold it.
struct TransientTextureHeld {
    handle_id: String,
    shape: OneOffAcquisitionShape,
    texture: PooledTextureHandle,
    nodes_holding_it: usize,
}

/// The textures of the transients of one project's nodes, each held until
/// the last node holding it lets go.
#[derive(Default)]
pub(crate) struct TransientTexturesOfOneProject {
    held: Mutex<Vec<TransientTextureHeld>>,
}

impl TransientTexturesOfOneProject {
    /// Hold a texture of `shape` for one more transient of a node already
    /// holding those under `held_by_the_node`, answering the handle id it is
    /// registered under: the first another node holds that this one does not,
    /// or one `allocate` registers.
    pub(crate) fn hold_one_for_a_node(
        &self,
        shape: &OneOffAcquisitionShape,
        held_by_the_node: &[String],
        allocate: impl FnOnce() -> Result<(String, PooledTextureHandle)>,
    ) -> Result<String> {
        let mut held = self.held.lock();
        if let Some(shared) = held.iter_mut().find(|texture| {
            texture.shape == *shape && !held_by_the_node.contains(&texture.handle_id)
        }) {
            shared.nodes_holding_it += 1;
            return Ok(shared.handle_id.clone());
        }
        let (handle_id, texture) = allocate()?;
        held.push(TransientTextureHeld {
            handle_id: handle_id.clone(),
            shape: shape.clone(),
            texture,
            nodes_holding_it: 1,
        });
        Ok(handle_id)
    }

    /// Let go of the texture under `handle_id` for one node, answering it
    /// where no other node holds it: it is owed its registration's release.
    pub(crate) fn let_go_for_a_node(&self, handle_id: &str) -> Option<PooledTextureHandle> {
        let mut held = self.held.lock();
        let place = held
            .iter()
            .position(|texture| texture.handle_id == handle_id)?;
        held[place].nodes_holding_it -= 1;
        (held[place].nodes_holding_it == 0).then(|| held.remove(place).texture)
    }

    /// Free the texture under `handle_id` as soon as nothing holds it,
    /// without waiting out the pool's idle window, where one node alone
    /// holds it.
    pub(crate) fn flag_freed_as_soon_as_unheld_where_one_node_holds_it(&self, handle_id: &str) {
        if let Some(held) = self
            .held
            .lock()
            .iter()
            .find(|texture| texture.handle_id == handle_id && texture.nodes_holding_it == 1)
        {
            held.texture.flag_its_pool_slot_freed_as_soon_as_unheld();
        }
    }

    /// How many textures the nodes of the project hold.
    #[cfg(test)]
    pub(crate) fn held_count(&self) -> usize {
        self.held.lock().len()
    }
}
