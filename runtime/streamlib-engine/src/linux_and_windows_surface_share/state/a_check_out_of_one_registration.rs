// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Checking out one registration of a surface, with its handles.

use std::sync::atomic::Ordering;

use super::{SurfaceHandleInTheTable, SurfaceMetadata, SurfacePlaneCheckout, SurfaceShareState};
use crate::core::context::surfaces_and_their_stores::surface_share_wire_verbs::RefusalOfACheckOutThatWaitedForItsWrites;
use crate::core::rhi::pool_slot_key_of_surface_id;

/// Why the table refuses a checkout of a surface's registration.
#[derive(Debug, thiserror::Error)]
pub(crate) enum SurfaceCheckOutOfARegistrationRefusal {
    /// Nothing is registered under the surface id.
    #[error("surface not found")]
    NotRegistered,
    /// The registration the checkout began on is gone or replaced.
    #[error(transparent)]
    AfterItsWait(#[from] RefusalOfACheckOutThatWaitedForItsWrites),
}

impl SurfacePlaneCheckout {
    /// What a lookup of `metadata` answers, the table's own handles included.
    pub(super) fn of(metadata: &SurfaceMetadata) -> Self {
        Self {
            registration_number: metadata.registration_number,
            plane_handles: metadata.plane_handles.clone(),
            plane_sizes: metadata.plane_sizes.clone(),
            plane_offsets: metadata.plane_offsets.clone(),
            plane_strides: metadata.plane_strides.clone(),
            drm_format_modifier: metadata.drm_format_modifier,
            handle_type: metadata.handle_type.clone(),
            produce_done_handles: metadata.produce_done_handles.clone(),
            consume_done_handle: metadata.consume_done_handle.clone(),
            current_image_layout: metadata.current_image_layout.load(Ordering::Acquire),
            vk_image_type: metadata.vk_image_type,
            vk_image_mip_levels: metadata.vk_image_mip_levels,
            vk_image_array_layers: metadata.vk_image_array_layers,
            vk_image_samples: metadata.vk_image_samples,
            vk_image_tiling: metadata.vk_image_tiling,
            vk_image_usage: metadata.vk_image_usage,
            vk_image_allocation_size: metadata.vk_image_allocation_size,
            vk_memory_type_index: metadata.vk_memory_type_index,
            exporting_device_uuid: metadata.exporting_device_uuid.clone(),
            tensor_layout: metadata.tensor_layout.clone(),
            pixel_planes_within_one_allocation: metadata.pixel_planes_within_one_allocation.clone(),
        }
    }

    /// Every handle of the surface: the planes, then `produce_done` and `consume_done` where the
    /// registration carries them, the order a peer peels the trailing timelines off in. The
    /// process given them signals `produce_done` only where `it_acquired_the_surface_to_write`.
    pub(crate) fn into_every_handle(
        self,
        it_acquired_the_surface_to_write: bool,
    ) -> Vec<SurfaceHandleInTheTable> {
        self.plane_handles
            .into_iter()
            .chain(
                self.produce_done_handles
                    .map(|handles| handles.for_a_process(it_acquired_the_surface_to_write)),
            )
            .chain(self.consume_done_handle)
            .collect()
    }
}

impl SurfaceShareState {
    /// The number of the registration under `surface_id`, `None` when none is.
    pub(crate) fn registration_number_of(&self, surface_id: &str) -> Option<u64> {
        self.inner
            .surfaces
            .read()
            .get(pool_slot_key_of_surface_id(surface_id))
            .map(|metadata| metadata.registration_number)
    }

    /// Check out the registration under `surface_id`, numbered
    /// `registration_number` where the caller began on one. Taken under the
    /// table's lock, and refused when the registration the caller began on is
    /// gone or replaced. The handles stay open while the answer holds them,
    /// whatever is released meanwhile.
    pub(crate) fn check_out_one_registration(
        &self,
        surface_id: &str,
        registration_number: Option<u64>,
    ) -> Result<SurfacePlaneCheckout, SurfaceCheckOutOfARegistrationRefusal> {
        let mut surfaces = self.inner.surfaces.write();
        let registered_now = surfaces.get_mut(pool_slot_key_of_surface_id(surface_id));
        let metadata = match (registered_now, registration_number) {
            (Some(metadata), None) => metadata,
            (Some(metadata), Some(began_on)) if metadata.registration_number == began_on => {
                metadata
            }
            (Some(_), Some(_)) => {
                return Err(RefusalOfACheckOutThatWaitedForItsWrites::RegisteredAnew {
                    surface_id: surface_id.to_string(),
                }
                .into());
            }
            (None, Some(_)) => {
                return Err(RefusalOfACheckOutThatWaitedForItsWrites::Released {
                    surface_id: surface_id.to_string(),
                }
                .into());
            }
            (None, None) => return Err(SurfaceCheckOutOfARegistrationRefusal::NotRegistered),
        };
        metadata.checkout_count += 1;
        Ok(SurfacePlaneCheckout::of(metadata))
    }
}
