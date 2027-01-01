// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::HashMap;
use std::sync::{Arc, PoisonError};

use super::node_output_pool_slots_kept_until_unheld::NodeOutputPoolSlotsKeptUntilUnheld;
use super::{EscalateHandleRegistry, RegisteredHandle};
use crate::core::context::texture_pools_and_rings::gpu_pool_claim_table::{
    GpuPoolClaimTableRowLease, GpuPoolClaimTablesOfOnePool,
};
use crate::core::context::texture_pools_and_rings::lease_aware_pool_slot_ring::{
    LeaseAwarePoolSlot, LeaseAwarePoolSlotResource, PoolSlotReuse,
};
use crate::core::context::texture_pools_and_rings::node_output_surface_pool::{
    NodeOutputSurfacePool, NodeOutputSurfacePoolHandOff, NodeOutputSurfacePoolRefusedFreshSlot,
    OutputFramesKeptByTheOutputLinksOfOneNode,
};
use crate::core::context::{
    GpuContext, SurfaceStore, TextureRegistration, gpu_pool_claim_table_row_for_a_shared_slot,
};
use crate::core::rhi::{TensorStorageBufferLayout, TextureFormat, TextureUsages};
use crate::core::{Error, Result};
use streamlib_ipc_types::GpuPoolSlotFrameDescriptorBody;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NodeOutputTextureDescriptor {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) format: TextureFormat,
    pub(crate) usage: TextureUsages,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NodeOutputSlotDescriptor {
    Texture(NodeOutputTextureDescriptor),
    StorageBuffer(TensorStorageBufferLayout),
}

pub(crate) struct NodeOutputPoolSlot {
    registered_handle: RegisteredHandle,
    /// The resource's handle count once allocation and registration settled —
    /// every share the engine itself keeps. A count above it is a reader.
    strong_count_with_no_holder: usize,
    /// A texture slot's registration in the parent's texture cache, which a
    /// consumer in the parent resolves the slot to a share of.
    texture_cache_registration: Option<TextureCacheRegistrationOfAPoolSlot>,
    gpu_pool_claim_table_row: Option<GpuPoolClaimTableRowLease>,
}

impl NodeOutputPoolSlot {
    pub(super) fn registered_handle(&self) -> &RegisteredHandle {
        &self.registered_handle
    }

    /// The claim table row other interpreters claim this slot's frames in.
    pub(crate) fn claim_table_row(&self) -> Option<&GpuPoolClaimTableRowLease> {
        self.gpu_pool_claim_table_row.as_ref()
    }
}

/// A texture slot's registration in the parent's texture cache, and its handle
/// count with no reader.
struct TextureCacheRegistrationOfAPoolSlot {
    registration: TextureRegistration,
    strong_count_with_no_holder: usize,
}

impl TextureCacheRegistrationOfAPoolSlot {
    fn of_the_slot(host: &GpuContext, pool_slot_key: &str) -> Option<Self> {
        let registration = host.producer_registered_texture_for_surface_id(pool_slot_key)?;
        let strong_count_with_no_holder = registration.strong_count();
        Some(Self {
            registration,
            strong_count_with_no_holder,
        })
    }

    fn is_held_by_a_reader(&self) -> bool {
        self.registration.strong_count() > self.strong_count_with_no_holder
    }
}

fn pooled_resource_strong_count(registered_handle: &RegisteredHandle) -> Option<usize> {
    match registered_handle {
        RegisteredHandle::Texture { texture, .. } => Some(texture.texture().strong_count()),
        RegisteredHandle::Buffer { buffer } => Some(buffer.strong_count()),
        _ => None,
    }
}

impl LeaseAwarePoolSlotResource for NodeOutputPoolSlot {
    fn is_held_in_this_process(&self) -> bool {
        pooled_resource_strong_count(&self.registered_handle)
            .is_some_and(|strong_count| strong_count > self.strong_count_with_no_holder)
            || self
                .texture_cache_registration
                .as_ref()
                .is_some_and(TextureCacheRegistrationOfAPoolSlot::is_held_by_a_reader)
    }

    fn gpu_pool_claim_table_row(&self) -> Option<&GpuPoolClaimTableRowLease> {
        self.gpu_pool_claim_table_row.as_ref()
    }
}

type NodeOutputPool = NodeOutputSurfacePool<NodeOutputPoolSlot>;

/// Pool key → the descriptor its slots were allocated for, and the pool.
#[derive(Default)]
pub(crate) struct NodeOutputPoolsOfOneHelper {
    pools_by_key: HashMap<String, (NodeOutputSlotDescriptor, NodeOutputPool)>,
    /// The claim tables each pool key's slots lease their rows from, kept
    /// across a descriptor change so a replaced pool's rows stay retired.
    claim_tables_by_pool_key: HashMap<String, GpuPoolClaimTablesOfOnePool>,
    /// Slots of pools a descriptor change replaced or the node let go of, kept
    /// until nothing holds them.
    retiring_slots: NodeOutputPoolSlotsKeptUntilUnheld,
    /// Set by the helper's teardown drain: nothing drains the pools again, so
    /// a slot handed in after it would never be released.
    drained_at_the_helpers_teardown: bool,
    /// What the links on the helper's outputs keep of its frames; every pool
    /// keeps room for all of them, since no pool is bound to one port.
    output_frames_kept_by_its_output_links: Arc<OutputFramesKeptByTheOutputLinksOfOneNode>,
}

/// What one helper's pools answer when asked for a pool's next frame without
/// allocating.
pub(crate) enum NodeOutputFrameHandOff {
    /// A reused slot's frame, under its published id.
    Published(NodeOutputFramePublished),
    NeedsAFreshSlot,
}

pub(crate) struct NodeOutputFramePublished {
    pub(crate) published_frame_id: String,
    pub(crate) gpu_pool_slot_frame: Option<GpuPoolSlotFrameDescriptorBody>,
}

impl NodeOutputFramePublished {
    /// A one-off acquisition's handle, which no claim table covers.
    pub(crate) fn of_a_one_off(handle_id: String) -> Self {
        Self {
            published_frame_id: handle_id,
            gpu_pool_slot_frame: None,
        }
    }

    fn of_the_slot(slot: &LeaseAwarePoolSlot<NodeOutputPoolSlot>) -> Self {
        Self {
            published_frame_id: slot.currently_published_frame_id(),
            gpu_pool_slot_frame: slot.resource().claim_table_row().map(|claim_table_row| {
                GpuPoolSlotFrameDescriptorBody {
                    pool: claim_table_row.table().pool_uuid(),
                    slot: claim_table_row.row_index(),
                    generation: slot.published_frame_generation(),
                    timeline_value: 0,
                    image_layout: 0,
                }
            }),
        }
    }
}

/// What one helper's pools answer when handed a freshly allocated slot.
pub(crate) enum NodeOutputFreshSlotHandOff {
    /// The fresh slot's first frame, under its published id.
    Published(NodeOutputFramePublished),
    /// The pools refused the slot — the helper was torn down while it was
    /// allocated, the pool is at its capacity, or it is not a poolable
    /// resource — and it is owed its release.
    Refused {
        refusal: Error,
        slot_owed_its_release: ReleasedNodeOutputPoolSlot,
    },
}

/// A slot this helper's pools no longer hold, owed the release every
/// registered handle of its kind is owed.
pub(crate) struct ReleasedNodeOutputPoolSlot {
    /// The key the slot's resource is registered under — never a frame id.
    pub(crate) pool_slot_key: String,
    pub(crate) registered_handle: RegisteredHandle,
}

impl NodeOutputPoolsOfOneHelper {
    /// No pools yet, each sized for what `output_frames_kept_by_its_output_links`
    /// records once it is.
    pub(crate) fn sized_for_what_its_output_links_keep(
        output_frames_kept_by_its_output_links: Arc<OutputFramesKeptByTheOutputLinksOfOneNode>,
    ) -> Self {
        Self {
            output_frames_kept_by_its_output_links,
            ..Self::default()
        }
    }

    /// Hand out the next frame of the pool under `pool_key` when it needs no
    /// fresh slot, answering — refused or not — every slot a descriptor change
    /// retired, each owed its release.
    ///
    /// A request whose descriptor differs from the pool's replaces the pool: a
    /// ring whose extent changed publishes into slots the new size, never into
    /// the old ones. Nothing here calls into Vulkan, so it runs outside the
    /// escalate scope.
    pub(crate) fn hand_off_a_reusable_frame(
        &mut self,
        host: &GpuContext,
        pool_key: &str,
        rotation_depth: usize,
        descriptor: &NodeOutputSlotDescriptor,
    ) -> (
        Result<NodeOutputFrameHandOff>,
        Vec<ReleasedNodeOutputPoolSlot>,
    ) {
        if let Err(refusal) = self.refuse_after_the_helpers_teardown(pool_key) {
            return (Err(refusal), Vec::new());
        }
        let surface_store = host.surface_store();
        let check_out_leases = surface_store
            .as_ref()
            .and_then(SurfaceStore::check_out_lease_registry);
        let minted_frame_generations = host.lease_aware_pool_minted_frame_generations();
        self.replace_the_pool_if_its_descriptor_changed(pool_key, descriptor);
        let released_slots = self
            .retiring_slots
            .take_each_slot_nobody_holds(check_out_leases, minted_frame_generations);
        let kept_by_the_output_links = self
            .output_frames_kept_by_its_output_links
            .kept_by_every_output_link();
        let pool = self.pool_under(pool_key, descriptor);
        pool.keep_room_for_what_its_output_links_keep(kept_by_the_output_links);
        let handed_off = pool
            .hand_off_a_reusable_frame(rotation_depth, check_out_leases, minted_frame_generations)
            .map(|handed_off| match handed_off {
                NodeOutputSurfacePoolHandOff::ReusedSlot(slot) => {
                    NodeOutputFrameHandOff::Published(NodeOutputFramePublished::of_the_slot(slot))
                }
                NodeOutputSurfacePoolHandOff::NeedsAFreshSlot => {
                    NodeOutputFrameHandOff::NeedsAFreshSlot
                }
            });
        (handed_off, released_slots)
    }

    /// Add a slot allocated after [`Self::hand_off_a_reusable_frame`] asked
    /// for one to the pool under `pool_key`, and hand out its first frame.
    pub(crate) fn hand_off_a_fresh_slot(
        &mut self,
        host: &GpuContext,
        pool_key: &str,
        descriptor: &NodeOutputSlotDescriptor,
        pool_slot_key: String,
        registered_handle: RegisteredHandle,
    ) -> NodeOutputFreshSlotHandOff {
        let refused =
            |refusal, pool_slot_key, registered_handle| NodeOutputFreshSlotHandOff::Refused {
                refusal,
                slot_owed_its_release: ReleasedNodeOutputPoolSlot {
                    pool_slot_key,
                    registered_handle,
                },
            };
        if let Err(refusal) = self.refuse_after_the_helpers_teardown(pool_key) {
            return refused(refusal, pool_slot_key, registered_handle);
        }
        let Some(strong_count_with_no_holder) = pooled_resource_strong_count(&registered_handle)
        else {
            let refusal = Error::GpuError(format!(
                "node output pool '{pool_key}' was handed a slot that is neither a pooled \
                 texture nor a tensor storage buffer"
            ));
            return refused(refusal, pool_slot_key, registered_handle);
        };
        let texture_cache_registration =
            TextureCacheRegistrationOfAPoolSlot::of_the_slot(host, &pool_slot_key);
        let surface_store = host.surface_store();
        let gpu_pool_claim_table_row = gpu_pool_claim_table_row_for_a_shared_slot(
            self.claim_tables_by_pool_key
                .entry(pool_key.to_string())
                .or_insert_with(|| GpuPoolClaimTablesOfOnePool::named(pool_key)),
            surface_store.as_ref(),
            &pool_slot_key,
        );
        self.replace_the_pool_if_its_descriptor_changed(pool_key, descriptor);
        match self.pool_under(pool_key, descriptor).hand_off_a_fresh_slot(
            pool_slot_key,
            NodeOutputPoolSlot {
                registered_handle,
                strong_count_with_no_holder,
                texture_cache_registration,
                gpu_pool_claim_table_row,
            },
            surface_store
                .as_ref()
                .and_then(SurfaceStore::check_out_lease_registry),
            host.lease_aware_pool_minted_frame_generations(),
        ) {
            Ok(slot) => {
                NodeOutputFreshSlotHandOff::Published(NodeOutputFramePublished::of_the_slot(slot))
            }
            Err(NodeOutputSurfacePoolRefusedFreshSlot {
                refusal,
                pool_slot_key,
                resource,
            }) => refused(refusal, pool_slot_key, resource.registered_handle),
        }
    }

    /// Retire the frame `published_frame_id`, whose pixels never come, as a
    /// reuse of its slot retires it: whoever names it from now on is refused.
    /// Answers whether a slot here still published it. A reader that picked
    /// the frame up before this reads the slot as it is.
    fn retire_a_frame_whose_pixels_never_come(
        &mut self,
        host: &GpuContext,
        published_frame_id: &str,
    ) -> bool {
        let surface_store = host.surface_store();
        let mut reuse = PoolSlotReuse::over(
            surface_store
                .as_ref()
                .and_then(SurfaceStore::check_out_lease_registry),
        );
        let mut minted_frame_generations_held = host
            .lease_aware_pool_minted_frame_generations()
            .held_for_a_hand_off();
        let Some(slot) = self
            .pools_by_key
            .values_mut()
            .flat_map(|(_, pool)| pool.slots_mut())
            .chain(self.retiring_slots.slots_mut())
            .find(|slot| slot.currently_published_frame_id() == published_frame_id)
        else {
            return false;
        };
        slot.publish_its_next_frame(&mut reuse, &mut minted_frame_generations_held);
        true
    }

    /// Retire the slots of each pool but the one under `pool_key`, each
    /// released at the first hand-off after nothing holds it.
    pub(crate) fn retire_each_pool_but(&mut self, pool_key: &str) {
        let retired = self
            .pools_by_key
            .extract_if(|key, _| key != pool_key)
            .flat_map(|(_, (_, pool))| pool.into_slots());
        self.retiring_slots.keep(retired);
    }

    /// The key of each pool.
    #[cfg(test)]
    pub(crate) fn pool_keys(&self) -> Vec<String> {
        self.pools_by_key.keys().cloned().collect()
    }

    /// Whether a descriptor change retired slots something still holds.
    #[cfg(test)]
    pub(crate) fn has_retiring_slots(&self) -> bool {
        !self.retiring_slots.is_empty()
    }

    fn refuse_after_the_helpers_teardown(&self, pool_key: &str) -> Result<()> {
        if self.drained_at_the_helpers_teardown {
            return Err(Error::Runtime(format!(
                "node output pool '{pool_key}' was asked for a frame after its helper \
                 process was torn down"
            )));
        }
        Ok(())
    }

    fn replace_the_pool_if_its_descriptor_changed(
        &mut self,
        pool_key: &str,
        descriptor: &NodeOutputSlotDescriptor,
    ) {
        if let Some((existing_descriptor, _)) = self.pools_by_key.get(pool_key)
            && existing_descriptor != descriptor
            && let Some((_, replaced_pool)) = self.pools_by_key.remove(pool_key)
        {
            self.retiring_slots.keep(replaced_pool.into_slots());
        }
    }

    fn pool_under(
        &mut self,
        pool_key: &str,
        descriptor: &NodeOutputSlotDescriptor,
    ) -> &mut NodeOutputPool {
        let (_, pool) = self
            .pools_by_key
            .entry(pool_key.to_string())
            .or_insert_with(|| {
                (
                    descriptor.clone(),
                    NodeOutputSurfacePool::new(pool_key.to_string()),
                )
            });
        pool
    }

    /// Every slot of every pool, retiring ones included, for the helper's
    /// teardown: each one nobody holds, owed its release now, and the ones a
    /// reader still holds, kept until it lets go. Every hand-off after it is
    /// refused.
    pub(crate) fn drain_at_the_helpers_teardown(
        &mut self,
        host: &GpuContext,
    ) -> (
        Vec<ReleasedNodeOutputPoolSlot>,
        NodeOutputPoolSlotsKeptUntilUnheld,
    ) {
        self.drained_at_the_helpers_teardown = true;
        let mut slots_of_the_helper = std::mem::take(&mut self.retiring_slots);
        slots_of_the_helper.keep(
            self.pools_by_key
                .drain()
                .flat_map(|(_, (_, pool))| pool.into_slots()),
        );
        let surface_store = host.surface_store();
        let unheld_slots = slots_of_the_helper.take_each_slot_nobody_holds(
            surface_store
                .as_ref()
                .and_then(SurfaceStore::check_out_lease_registry),
            host.lease_aware_pool_minted_frame_generations(),
        );
        (unheld_slots, slots_of_the_helper)
    }
}

impl EscalateHandleRegistry {
    /// What retires each frame of `published_frame_ids` the helper's pools
    /// handed out, for a tick answered naming them whose submission never
    /// comes.
    pub(crate) fn what_retires_frames_whose_pixels_never_come(
        &self,
        host: &GpuContext,
        published_frame_ids: Vec<String>,
    ) -> Box<dyn FnOnce() + Send> {
        let node_output_pools = Arc::clone(&self.node_output_pools);
        let host = host.clone();
        Box::new(move || {
            let mut pools = node_output_pools
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            for published_frame_id in published_frame_ids {
                let retired =
                    pools.retire_a_frame_whose_pixels_never_come(&host, &published_frame_id);
                tracing::warn!(
                    published_frame_id,
                    retired,
                    "a frame its node was answered with is never drawn: its readers are refused"
                );
            }
        })
    }
}

pub(super) fn released_slot(
    slot: LeaseAwarePoolSlot<NodeOutputPoolSlot>,
) -> ReleasedNodeOutputPoolSlot {
    ReleasedNodeOutputPoolSlot {
        pool_slot_key: slot.pool_slot_key().to_string(),
        registered_handle: slot.into_resource().registered_handle,
    }
}
