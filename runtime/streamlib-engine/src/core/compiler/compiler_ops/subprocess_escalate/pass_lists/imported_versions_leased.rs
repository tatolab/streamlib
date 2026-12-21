// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The version of a frame each imported slot of a retained program reads,
//! leased once per version rather than once per tick.
//!
//! A reader on a faster beat than its producer, a 60 Hz composite over a
//! 15 Hz mask, names the same `slot#generation` for several ticks. The first
//! tick naming it claims the frame against its producer's reuse; every later
//! tick naming it shares that one claim. The program keeps the claim while
//! its reader names the version, and each tick reading it holds it with what
//! its submission reads, so once the reader names another version the claim
//! is let go only as the last submission that sampled the frame completes.
//! A tick reads exactly the version it names: while the claim is held its
//! producer cannot hand the slot out again, so the id never names newer
//! pixels.
//!
//! A program a released registration invalidates lets go of its leases
//! lazily: at its next delta, which finds it invalidated or installs the
//! declaration replacing it, or as its helper is torn down. The release alone
//! does not reach the program, so until one of those the version each import
//! last named stays leased, keeping that one slot from its producer.

use std::sync::Arc;

use super::resources_of_a_list::ResourceKnownAtDeclaration;
use crate::core::context::{
    FrameOfAGpuPoolSlotNotRead, GpuContextLimitedAccess, SurfaceClaimedAgainstProducerReuse,
};
use crate::iceoryx2::{
    FrameProgramDeltaImportedSlot, FrameProgramTickRefusal, GpuPoolSlotFrameDescriptorBody,
};

/// One claim on a version of an imported frame, shared by every tick that
/// reads it and let go once the last of them, and its reader, let it go.
pub(super) type ImportedVersionLease = Arc<SurfaceClaimedAgainstProducerReuse>;

/// The version one imported slot named, its surface id and its lease.
#[derive(Clone)]
pub(super) struct ImportedVersionNamedByOneSlot {
    named: FrameProgramDeltaImportedSlot,
    pub(super) surface_id: String,
    pub(super) lease: ImportedVersionLease,
}

/// The version each imported slot of one declaration of a program last
/// named, by the import's place among the program's imports, each leased
/// while its reader names it.
#[derive(Default)]
pub(super) struct ImportedVersionsLeasedByEachSlot {
    by_import: Vec<Option<ImportedVersionNamedByOneSlot>>,
}

impl ImportedVersionsLeasedByEachSlot {
    /// The version the import at `import` reads this tick, named `named` and
    /// checked to be what `expected` names: the one the slot already leases
    /// where it names the same version, its lease shared and its generation
    /// read again from its claim-table row, or else the frame `named` names,
    /// claimed as [`imported_frame_claimed`] claims it.
    pub(super) fn version_named(
        &self,
        sandbox: &GpuContextLimitedAccess,
        import: usize,
        named: FrameProgramDeltaImportedSlot,
        expected: &ResourceKnownAtDeclaration,
    ) -> Result<ImportedVersionNamedByOneSlot, FrameProgramTickRefusal> {
        if let Some(Some(leased)) = self.by_import.get(import)
            && leased.named == named
        {
            if frame_id_still_published(sandbox, named)? != leased.surface_id {
                return Err(FrameProgramTickRefusal::ImportedFrameRetired);
            }
            return Ok(leased.clone());
        }
        let (surface_id, claim) = imported_frame_claimed(sandbox, named, expected)?;
        Ok(ImportedVersionNamedByOneSlot {
            named,
            surface_id,
            lease: Arc::new(claim),
        })
    }

    /// Let go of every version leased, as a program that runs no more names
    /// none; each is held on only by the submissions still reading it. Called
    /// by the first delta finding the program invalidated, not by the release
    /// that invalidated it.
    pub(super) fn let_go_of_every_version(&mut self) {
        self.by_import.clear();
    }

    /// Lease `named_this_tick`, the version each import named in a tick
    /// that ran, by the import's place, in place of those leased
    /// before: a version an import no longer names is let go here, and held
    /// on only by the submissions still reading it. A claim holding no share
    /// of its frame keeps nothing from its producer, so it is not kept.
    pub(super) fn lease_the_versions_named(
        &mut self,
        named_this_tick: Vec<Option<ImportedVersionNamedByOneSlot>>,
    ) {
        self.by_import = named_this_tick
            .into_iter()
            .map(|named| named.filter(|leased| leased.lease.holds_a_share_of_the_frame()))
            .collect();
    }
}

/// The surface id of the frame `slot` names, claimed against its producer's
/// reuse, while its pool slot still publishes it, as the claim table here
/// reads it, checked to be what `expected` names: a texture of its format
/// created for at least its usage, a pixel buffer of its format, or a tensor
/// storage buffer of its layout. A frame its producer rehanded between the
/// table's reading and the claim is refused as retired.
fn imported_frame_claimed(
    sandbox: &GpuContextLimitedAccess,
    slot: FrameProgramDeltaImportedSlot,
    expected: &ResourceKnownAtDeclaration,
) -> Result<(String, SurfaceClaimedAgainstProducerReuse), FrameProgramTickRefusal> {
    let host_gpu_context = sandbox.host_inner();
    let surface_id = frame_id_still_published(sandbox, slot)?;
    let claimed = sandbox
        .claim_surface_against_producer_reuse(&surface_id)
        .map_err(|refusal| {
            tracing::debug!(%refusal, surface_id, "an imported frame's claim is refused");
            FrameProgramTickRefusal::ImportedFrameRetired
        })?;
    let of_its_shape = match expected {
        ResourceKnownAtDeclaration::Texture { format, usage } => host_gpu_context
            .resolve_texture_registration_by_surface_id(&surface_id, None, 0, 0)
            .is_ok_and(|registration| {
                registration.texture().format() == *format
                    && registration.texture().was_created_for(*usage)
            }),
        ResourceKnownAtDeclaration::PixelBuffer { format } => host_gpu_context
            .get_pixel_buffer(&surface_id)
            .is_ok_and(|buffer| buffer.format() == *format),
        ResourceKnownAtDeclaration::StorageBuffer(layout) => {
            host_gpu_context.the_buffer_in_the_parent_wide_map_has_the_layout(&surface_id, layout)
        }
    };
    if !of_its_shape {
        return Err(FrameProgramTickRefusal::ImportedFrameOfAnotherShape);
    }
    Ok((surface_id, claimed))
}

/// The surface id of the frame `slot` names while its pool slot still
/// publishes it, as the claim table here reads it; refused as not published
/// or as retired.
fn frame_id_still_published(
    sandbox: &GpuContextLimitedAccess,
    slot: FrameProgramDeltaImportedSlot,
) -> Result<String, FrameProgramTickRefusal> {
    sandbox
        .host_inner()
        .frame_id_of_a_gpu_pool_slot_frame_still_published(&GpuPoolSlotFrameDescriptorBody {
            pool: slot.pool,
            slot: slot.slot,
            generation: slot.generation,
            timeline_value: 0,
            image_layout: 0,
        })
        .map_err(|not_read| {
            tracing::debug!(?not_read, "an imported frame is refused");
            match not_read {
                FrameOfAGpuPoolSlotNotRead::NotPublished(_) => {
                    FrameProgramTickRefusal::ImportedFrameNotPublished
                }
                FrameOfAGpuPoolSlotNotRead::Retired(_) => {
                    FrameProgramTickRefusal::ImportedFrameRetired
                }
            }
        })
}
