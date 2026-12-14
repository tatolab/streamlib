// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Checking out one registration of a surface, its handles duplicated while
//! the table still holds them.

use std::os::fd::{BorrowedFd, OwnedFd};
use std::sync::atomic::Ordering;

use super::{SurfaceMetadata, SurfacePlaneCheckout, SurfaceShareState};
use crate::core::rhi::pool_slot_key_of_surface_id;

/// Why the table refuses a checkout of a surface's registration.
#[derive(Debug, thiserror::Error)]
pub(crate) enum SurfaceCheckOutOfARegistrationRefusal {
    /// Nothing is registered under the surface id.
    #[error("surface not found")]
    NotRegistered,
    /// The registration the checkout began on was released before it was
    /// handed out.
    #[error(
        "surface {surface_id:?} was released while its checkout waited for its writes, so \
         nothing is handed out"
    )]
    ReleasedDuringTheCheckout { surface_id: String },
    /// The registration the checkout began on was released, and another made
    /// under the same id, before it was handed out.
    #[error(
        "surface {surface_id:?} was registered anew while its checkout waited for the writes \
         of the registration before; check the new registration out"
    )]
    RegisteredAnewDuringTheCheckout { surface_id: String },
    /// A handle of the registration could not be duplicated for the reply.
    #[error("failed to dup {handle_name} FD: {os_error}")]
    HandleNotDuplicated {
        handle_name: &'static str,
        os_error: std::io::Error,
    },
}

impl SurfacePlaneCheckout {
    /// What a lookup of `metadata` answers, the table's own fds included.
    pub(super) fn of(metadata: &SurfaceMetadata) -> Self {
        Self {
            registration_number: metadata.registration_number,
            dma_buf_fds: metadata.dma_buf_fds.clone(),
            plane_sizes: metadata.plane_sizes.clone(),
            plane_offsets: metadata.plane_offsets.clone(),
            plane_strides: metadata.plane_strides.clone(),
            drm_format_modifier: metadata.drm_format_modifier,
            handle_type: metadata.handle_type.clone(),
            produce_done_fd: metadata.produce_done_fd,
            consume_done_fd: metadata.consume_done_fd,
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
}

/// Duplicate every plane fd of `registered`, then `produce_done` and
/// `consume_done` where it carries them, in that order — the order a peer
/// peels the trailing timeline fds off in. The duplicates are owned apart
/// from the table's own fds; on a partial failure every one already taken is
/// closed. Takes the registration as the table holds it, so only a caller
/// holding the table's lock can reach its fds.
fn duplicate_the_handles_of(
    registered: &SurfaceMetadata,
) -> Result<Vec<OwnedFd>, SurfaceCheckOutOfARegistrationRefusal> {
    registered
        .dma_buf_fds
        .iter()
        .map(|fd| (*fd, "DMA-BUF"))
        .chain(registered.produce_done_fd.map(|fd| (fd, "produce_done")))
        .chain(registered.consume_done_fd.map(|fd| (fd, "consume_done")))
        .map(|(table_fd, handle_name)| {
            // SAFETY: `registered` is borrowed out of the table under its
            // lock. The table owns `table_fd` until `release_surface` closes
            // it, which takes the same lock, so the fd stays open for this
            // borrow.
            unsafe { BorrowedFd::borrow_raw(table_fd) }
                .try_clone_to_owned()
                .map_err(
                    |os_error| SurfaceCheckOutOfARegistrationRefusal::HandleNotDuplicated {
                        handle_name,
                        os_error,
                    },
                )
        })
        .collect()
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
    /// `registration_number` where the caller began on one, with its handles
    /// duplicated when `duplicate_the_handles`. Taken under the table's lock,
    /// so no release closes a handle before it is duplicated, and refused
    /// when the registration the caller began on is gone or replaced.
    pub(crate) fn check_out_one_registration(
        &self,
        surface_id: &str,
        registration_number: Option<u64>,
        duplicate_the_handles: bool,
    ) -> Result<(SurfacePlaneCheckout, Vec<OwnedFd>), SurfaceCheckOutOfARegistrationRefusal> {
        let mut surfaces = self.inner.surfaces.write();
        let registered_now = surfaces.get_mut(pool_slot_key_of_surface_id(surface_id));
        let metadata = match (registered_now, registration_number) {
            (Some(metadata), None) => metadata,
            (Some(metadata), Some(began_on)) if metadata.registration_number == began_on => {
                metadata
            }
            (Some(_), Some(_)) => {
                return Err(
                    SurfaceCheckOutOfARegistrationRefusal::RegisteredAnewDuringTheCheckout {
                        surface_id: surface_id.to_string(),
                    },
                );
            }
            (None, Some(_)) => {
                return Err(
                    SurfaceCheckOutOfARegistrationRefusal::ReleasedDuringTheCheckout {
                        surface_id: surface_id.to_string(),
                    },
                );
            }
            (None, None) => return Err(SurfaceCheckOutOfARegistrationRefusal::NotRegistered),
        };
        let checkout = SurfacePlaneCheckout::of(metadata);
        let duplicated_handles = if duplicate_the_handles {
            duplicate_the_handles_of(metadata)?
        } else {
            Vec::new()
        };
        metadata.checkout_count += 1;
        Ok((checkout, duplicated_handles))
    }
}
