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
//! A version read is never a newer one's pixels: while the claim is held its
//! producer cannot hand the slot out again. A tick reads exactly the version it
//! names, but for a frame named ready-or-previous, as below.
//!
//! A frame a delta marks ready-or-previous comes from a node on another rate,
//! so the tick has nothing to wait for it with, and the slot goes on reading
//! the version before while it awaits one the GPU still writes. It awaits one
//! at a time, so it always comes to a version that completes, however fast its
//! producer names newer ones. A tick behind the step barrier reads what it
//! names or is refused: a stepped clock draws the same pictures every time,
//! and no older one passes for the one it waited for.
//!
//! A program resolved against a compute kernel lets go of its leases as the
//! helper releases the kernel's last registration. One resolved against a
//! one-off the helper releases lets go of them lazily: at its next delta,
//! which finds it invalidated or installs the declaration replacing it, or as
//! its helper is torn down.

use std::sync::{Arc, Mutex, PoisonError};

use super::resources_of_a_list::ResourceKnownAtDeclaration;
use crate::core::context::texture_pools_and_rings::surface_completion_timeline::SurfaceCompletionSignaled;
use crate::core::context::{
    FrameOfAGpuPoolSlotNotRead, GpuContext, GpuContextLimitedAccess,
    SurfaceClaimedAgainstProducerReuse,
};
use crate::core::rhi::{PixelFormat, TextureFormat, TextureUsages};
use crate::iceoryx2::{
    FrameProgramDeltaImportedSlot, FrameProgramTickRefusal, GpuPoolSlotFrameDescriptorBody,
};

/// One claim on a version of an imported frame, shared by every tick that
/// reads it and let go once the last of them, and its reader, let it go.
pub(super) type ImportedVersionLease = Arc<SurfaceClaimedAgainstProducerReuse>;

/// A version of an imported frame, by its import's place among the program's
/// imports and its surface id.
type VersionOfAnImport = (usize, String);

/// What the line of a tick answered says of the versions it read.
#[derive(Default)]
pub(crate) struct VersionsTheLatestTickRead {
    /// Those it was the first to claim; one whose claim it shares with an
    /// earlier tick is not among them.
    pub(crate) claimed: Vec<VersionOfAnImport>,
    /// Those whose latest write the GPU had not completed as the tick picked
    /// them.
    pub(crate) still_written: Vec<VersionOfAnImport>,
}

/// [`VersionsTheLatestTickRead`] of a helper, noted only while the line of a
/// tick answered is logged.
#[derive(Default)]
pub(super) struct VersionsNotedOfTheLatestTick(Mutex<VersionsTheLatestTickRead>);

impl VersionsNotedOfTheLatestTick {
    fn note(&self, noting: impl FnOnce(&mut VersionsTheLatestTickRead)) {
        if tracing::enabled!(
            target: "streamlib::frame_program_compile",
            tracing::Level::DEBUG
        ) {
            noting(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner));
        }
    }

    pub(super) fn take(&self) -> VersionsTheLatestTickRead {
        std::mem::take(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// The version one imported slot named, its surface id and its lease.
#[derive(Clone)]
pub(super) struct ImportedVersionNamedByOneSlot {
    named: FrameProgramDeltaImportedSlot,
    /// The number of the message that brought the helper the frame, as the
    /// delta naming it last says; 0 where none did.
    pub(super) brought_by_message: u64,
    pub(super) surface_id: String,
    pub(super) lease: ImportedVersionLease,
    /// The extent of the frame where a slot of a texture samples a copy of it,
    /// a pixel buffer or a texture not created to be sampled; `None` for a
    /// frame read as it is.
    pub(super) sampled_from_a_copy_of: Option<(u32, u32)>,
}

/// A version one imported slot was handed while the GPU still wrote it, and
/// the completion that ends the writes it had then: later work binding the
/// frame does not hold it back.
#[derive(Clone)]
struct ImportedVersionAwaited {
    version: ImportedVersionNamedByOneSlot,
    its_writes: SurfaceCompletionSignaled,
}

/// The version one imported slot reads in a tick, and the newer one it awaits.
#[derive(Clone)]
pub(super) struct ImportedVersionReadByOneSlot {
    pub(super) read: ImportedVersionNamedByOneSlot,
    awaited: Option<ImportedVersionAwaited>,
}

impl ImportedVersionReadByOneSlot {
    /// The version the slot reads, as the delta that named it did.
    pub(super) fn version_read(&self) -> FrameProgramDeltaImportedSlot {
        self.read.named
    }
}

/// The version each imported slot of one declaration of a program last read,
/// by the import's place among the program's imports, each leased until its
/// reader reads another.
#[derive(Default)]
pub(super) struct ImportedVersionsLeasedByEachSlot {
    by_import: Vec<Option<ImportedVersionReadByOneSlot>>,
}

impl ImportedVersionsLeasedByEachSlot {
    /// The version the import at `import` reads this tick, as
    /// [`Self::version_read_unless_retired`] picks it, but for a frame named
    /// ready-or-previous that is retired: free of the step barrier, its tick
    /// reads the version the slot holds from before, and is refused only where
    /// it holds none. The version is noted in `noted` where the tick claims it,
    /// or the GPU still writes it.
    pub(super) fn version_read(
        &self,
        sandbox: &GpuContextLimitedAccess,
        import: usize,
        named: FrameProgramDeltaImportedSlot,
        brought_by_message: u64,
        expected: &ResourceKnownAtDeclaration,
        noted: &VersionsNotedOfTheLatestTick,
    ) -> Result<ImportedVersionReadByOneSlot, FrameProgramTickRefusal> {
        let picked = match self.version_read_unless_retired(
            sandbox,
            import,
            named,
            brought_by_message,
            expected,
            noted,
        ) {
            Err(FrameProgramTickRefusal::ImportedFrameRetired)
                if may_read_the_version_before(sandbox, named) =>
            {
                self.version_held_from_before(sandbox, import, named)
                    .ok_or(FrameProgramTickRefusal::ImportedFrameRetired)
            }
            picked => picked,
        }?;
        noted.note(|versions| {
            let surface_id = &picked.read.surface_id;
            if writes_the_gpu_has_not_completed(sandbox, surface_id).is_some() {
                versions.still_written.push((import, surface_id.clone()));
            }
        });
        Ok(picked)
    }

    /// What the import at `import` reads in place of the retired frame `named`
    /// names: the version it awaited, once complete, or else the one it read
    /// before, while its pool still publishes it.
    fn version_held_from_before(
        &self,
        sandbox: &GpuContextLimitedAccess,
        import: usize,
        named: FrameProgramDeltaImportedSlot,
    ) -> Option<ImportedVersionReadByOneSlot> {
        let leased = self.by_import.get(import)?.as_ref()?;
        let awaited = version_still_awaited(sandbox, leased)
            .filter(|still| !still.awaited.version.named.names_the_same_frame_as(&named));
        let held = match awaited {
            Some(still) if still.is_complete => ImportedVersionReadByOneSlot {
                read: still.awaited.version.clone(),
                awaited: None,
            },
            still => ImportedVersionReadByOneSlot {
                read: leased.read.clone(),
                awaited: still.map(|still| still.awaited.clone()),
            },
        };
        (held.read.named.pool == named.pool
            && frame_id_still_published(sandbox, held.read.named).is_ok())
        .then_some(held)
    }

    /// The version the import at `import` reads this tick, named `named` and
    /// checked to be what `expected` names: the one the slot already leases
    /// where it names the same version, its lease shared and its generation
    /// read again from its claim-table row, or else the frame `named` names,
    /// claimed as [`imported_frame_claimed`] claims it. A frame named
    /// ready-or-previous whose writes the GPU has not completed is read only
    /// where the slot read nothing of its pool and extent before, or where the
    /// project's clock runs behind the step barrier: else the tick reads the
    /// version the slot awaited, where that one has completed, or the one it
    /// read before.
    fn version_read_unless_retired(
        &self,
        sandbox: &GpuContextLimitedAccess,
        import: usize,
        named: FrameProgramDeltaImportedSlot,
        brought_by_message: u64,
        expected: &ResourceKnownAtDeclaration,
        noted: &VersionsNotedOfTheLatestTick,
    ) -> Result<ImportedVersionReadByOneSlot, FrameProgramTickRefusal> {
        let leased = self.by_import.get(import).and_then(Option::as_ref);
        let awaited_before = leased.and_then(|leased| version_still_awaited(sandbox, leased));
        let the_version_named = || {
            let already_leased = leased
                .map(|leased| &leased.read)
                .into_iter()
                .chain(awaited_before.map(|still| &still.awaited.version))
                .find(|version| version.named.names_the_same_frame_as(&named));
            match already_leased {
                Some(version)
                    if frame_id_still_published(sandbox, named)? == version.surface_id =>
                {
                    Ok(ImportedVersionNamedByOneSlot {
                        brought_by_message,
                        ..version.clone()
                    })
                }
                Some(_) => Err(FrameProgramTickRefusal::ImportedFrameRetired),
                None => {
                    let ImportedFrameClaimed {
                        surface_id,
                        claim,
                        sampled_from_a_copy_of,
                    } = imported_frame_claimed(sandbox, named, expected)?;
                    if claim.holds_a_share_of_the_frame() {
                        noted.note(|versions| versions.claimed.push((import, surface_id.clone())));
                    }
                    Ok(ImportedVersionNamedByOneSlot {
                        named,
                        brought_by_message,
                        surface_id,
                        lease: Arc::new(claim),
                        sampled_from_a_copy_of,
                    })
                }
            }
        };
        let read_as_named = || {
            Ok(ImportedVersionReadByOneSlot {
                read: the_version_named()?,
                awaited: None,
            })
        };
        let Some(leased) = leased.filter(|leased| {
            may_read_the_version_before(sandbox, named)
                && leased.read.named.pool == named.pool
                && !leased.read.named.names_the_same_frame_as(&named)
                && frame_id_still_published(sandbox, leased.read.named).is_ok()
        }) else {
            return read_as_named();
        };
        let surface_id = frame_id_still_published(sandbox, named)?;
        let Some(its_writes) = writes_the_gpu_has_not_completed(sandbox, &surface_id) else {
            return read_as_named();
        };
        if !are_of_one_extent(sandbox, &leased.read.surface_id, &surface_id) {
            return read_as_named();
        }
        let awaiting_the_version_named = |its_writes| {
            the_version_named().map(|version| {
                Some(ImportedVersionAwaited {
                    version,
                    its_writes,
                })
            })
        };
        Ok(match awaited_before {
            Some(VersionStillAwaited {
                awaited,
                is_complete: true,
            }) => {
                if awaited.version.named.names_the_same_frame_as(&named) {
                    return read_as_named();
                }
                ImportedVersionReadByOneSlot {
                    read: awaited.version.clone(),
                    awaited: awaiting_the_version_named(its_writes)?,
                }
            }
            Some(_) => leased.clone(),
            None => ImportedVersionReadByOneSlot {
                read: leased.read.clone(),
                awaited: awaiting_the_version_named(its_writes)?,
            },
        })
    }

    /// Let go of every version leased, as a program that runs no more names
    /// none; each is held on only by the submissions still reading it.
    pub(super) fn let_go_of_every_version(&mut self) {
        self.by_import.clear();
    }

    /// Lease `read_this_tick`, the version each import read in a tick that
    /// ran and the one it awaits, by the import's place, in place of those
    /// leased before: a version an import reads no more is let go here, and held
    /// on only by the submissions still reading it. A claim holding no share
    /// of its frame keeps nothing from its producer, so it is not kept.
    pub(super) fn lease_the_versions_read(
        &mut self,
        read_this_tick: Vec<Option<ImportedVersionReadByOneSlot>>,
    ) {
        self.by_import = read_this_tick
            .into_iter()
            .map(|slot| slot.filter(|slot| slot.read.lease.holds_a_share_of_the_frame()))
            .collect();
    }
}

/// Whether a tick may read the version before the frame `named` names: where
/// it is named ready-or-previous, on a clock free of the step barrier.
fn may_read_the_version_before(
    sandbox: &GpuContextLimitedAccess,
    named: FrameProgramDeltaImportedSlot,
) -> bool {
    named.ready_or_previous != 0
        && !sandbox
            .host_inner()
            .graphics_frames_in_flight_budget()
            .holds_the_next_step_rather_than_drop()
}

/// The version a slot still awaits, and whether its writes were complete when
/// it was looked at: one still running then may be retired and signaled right
/// after, so whoever picks a version goes by that one look.
#[derive(Clone, Copy)]
struct VersionStillAwaited<'leased> {
    awaited: &'leased ImportedVersionAwaited,
    is_complete: bool,
}

/// The version `leased` awaits. One whose write never came is retired before
/// its value is signaled, so once that is reached nothing is left to await.
fn version_still_awaited<'leased>(
    sandbox: &GpuContextLimitedAccess,
    leased: &'leased ImportedVersionReadByOneSlot,
) -> Option<VersionStillAwaited<'leased>> {
    let awaited = leased.awaited.as_ref()?;
    let is_complete = is_complete(&awaited.its_writes);
    (!is_complete || frame_id_still_published(sandbox, awaited.version.named).is_ok()).then_some(
        VersionStillAwaited {
            awaited,
            is_complete,
        },
    )
}

/// The completion of the latest write submitted to the frame `surface_id`, or
/// reserved past it; `None` for a frame with nothing submitted or no
/// completion timeline, whose writer waited for it.
pub(super) fn latest_write_of_the_frame(
    host_gpu_context: &GpuContext,
    surface_id: &str,
) -> Option<SurfaceCompletionSignaled> {
    let completion_timeline =
        match host_gpu_context.producer_registered_texture_for_surface_id(surface_id) {
            Some(registration) => registration.completion_timeline().cloned(),
            None => host_gpu_context
                .buffer_of_the_slot_in_the_parent_wide_map(surface_id)
                .and_then(|buffer| buffer.completion_timeline().cloned()),
        }?;
    let value = completion_timeline.latest_write_submitted_or_reserved()?;
    Some(SurfaceCompletionSignaled {
        completion_timeline,
        value,
    })
}

/// [`latest_write_of_the_frame`] while the GPU has yet to reach it, read
/// without blocking. A timeline that can't be read holds no tick back: the
/// tick's own submission meets the failure.
fn writes_the_gpu_has_not_completed(
    sandbox: &GpuContextLimitedAccess,
    surface_id: &str,
) -> Option<SurfaceCompletionSignaled> {
    latest_write_of_the_frame(sandbox.host_inner(), surface_id)
        .filter(|its_writes| !is_complete(its_writes))
}

/// Whether the GPU has reached `completion`, a timeline that can't be read
/// taken as reached.
fn is_complete(completion: &SurfaceCompletionSignaled) -> bool {
    completion
        .completion_timeline
        .has_reached(completion.value)
        .unwrap_or(true)
}

/// Whether the frames `one` and `other` are textures of one extent, or
/// neither is a texture registered here.
fn are_of_one_extent(sandbox: &GpuContextLimitedAccess, one: &str, other: &str) -> bool {
    let extent_of = |surface_id| {
        sandbox
            .host_inner()
            .producer_registered_texture_for_surface_id(surface_id)
            .map(|registration| {
                let texture = registration.texture();
                (texture.width(), texture.height())
            })
    };
    extent_of(one) == extent_of(other)
}

/// An imported frame claimed against its producer's reuse.
struct ImportedFrameClaimed {
    surface_id: String,
    claim: SurfaceClaimedAgainstProducerReuse,
    /// As [`ImportedVersionNamedByOneSlot::sampled_from_a_copy_of`].
    sampled_from_a_copy_of: Option<(u32, u32)>,
}

/// The extent of the frame `surface_id` names, where a slot of a texture of
/// `format`, created for at least `usage`, reads it through a copy: a texture
/// of the format not created for `usage`, or a pixel buffer of the format's
/// pixels, that a copy may read, where `usage` names nothing a pass draws into
/// or stores to. `None` for any other frame.
fn extent_of_a_frame_copied_to_be_sampled(
    host_gpu_context: &GpuContext,
    surface_id: &str,
    format: TextureFormat,
    usage: TextureUsages,
) -> Option<(u32, u32)> {
    // `COPY_DST` rides every usage a declaration names, and a pass copying into
    // the import is refused where it runs.
    let read_through_a_copy =
        TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC | TextureUsages::COPY_DST;
    if !read_through_a_copy.contains(usage) {
        return None;
    }
    let copied_as = format.host_view_pixel_format()?;
    if let Some(registration) =
        host_gpu_context.producer_registered_texture_for_surface_id(surface_id)
    {
        let texture = registration.texture();
        return (texture.format() == format
            && !texture.was_created_for(usage)
            && texture.supports_transfer_read())
        .then(|| (texture.width(), texture.height()));
    }
    host_gpu_context
        .pooled_backing_held_in_this_process(surface_id)
        .filter(|pixel_buffer| pixel_buffer.format() == copied_as)
        .map(|pixel_buffer| (pixel_buffer.width, pixel_buffer.height))
}

/// Whether `surface_id` names a texture holding the pixels of `format` that a
/// copy may read, as a slot of a pixel buffer, which only a copy reads, takes.
fn is_a_texture_a_copy_reads_as(
    host_gpu_context: &GpuContext,
    surface_id: &str,
    format: PixelFormat,
) -> bool {
    host_gpu_context
        .producer_registered_texture_for_surface_id(surface_id)
        .is_some_and(|registration| {
            let texture = registration.texture();
            texture.format().host_view_pixel_format() == Some(format)
                && texture.supports_transfer_read()
        })
}

/// The frame `slot` names, claimed against its producer's reuse, while its
/// pool slot still publishes it, as the claim table here reads it, checked to
/// be what `expected` names: a texture of its format created for at least its
/// usage, a pixel buffer of its format, or a tensor storage buffer of its
/// layout. A node may hand on its picture as either of the first two, so a
/// slot of either takes a frame of the other holding the same pixels, a slot
/// of a texture only to sample or copy from; to sample, it takes a texture not
/// created for that too. A frame its producer rehanded between the table's
/// reading and the claim is refused as retired.
fn imported_frame_claimed(
    sandbox: &GpuContextLimitedAccess,
    slot: FrameProgramDeltaImportedSlot,
    expected: &ResourceKnownAtDeclaration,
) -> Result<ImportedFrameClaimed, FrameProgramTickRefusal> {
    let host_gpu_context = sandbox.host_inner();
    let surface_id = frame_id_still_published(sandbox, slot)?;
    let claim = sandbox
        .claim_surface_against_producer_reuse(&surface_id)
        .map_err(|refusal| {
            tracing::debug!(%refusal, surface_id, "an imported frame's claim is refused");
            FrameProgramTickRefusal::ImportedFrameRetired
        })?;
    let mut sampled_from_a_copy_of = None;
    let of_its_shape = match expected {
        ResourceKnownAtDeclaration::Texture { format, usage } => {
            sampled_from_a_copy_of = extent_of_a_frame_copied_to_be_sampled(
                host_gpu_context,
                &surface_id,
                *format,
                *usage,
            );
            sampled_from_a_copy_of.is_some()
                || host_gpu_context
                    .resolve_texture_registration_by_surface_id(&surface_id, None, 0, 0)
                    .is_ok_and(|registration| {
                        registration.texture().format() == *format
                            && registration.texture().was_created_for(*usage)
                    })
        }
        ResourceKnownAtDeclaration::PixelBuffer { format } => {
            is_a_texture_a_copy_reads_as(host_gpu_context, &surface_id, *format)
                || host_gpu_context
                    .get_pixel_buffer(&surface_id)
                    .is_ok_and(|buffer| buffer.format() == *format)
        }
        ResourceKnownAtDeclaration::StorageBuffer(layout) => {
            host_gpu_context.the_buffer_in_the_parent_wide_map_has_the_layout(&surface_id, layout)
        }
    };
    if !of_its_shape {
        return Err(FrameProgramTickRefusal::ImportedFrameOfAnotherShape);
    }
    Ok(ImportedFrameClaimed {
        surface_id,
        claim,
        sampled_from_a_copy_of,
    })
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
