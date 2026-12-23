// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Submitting a staging copy and answering it at its submit or once it has
//! completed, publishing the layout it settled, and refusing a surface or
//! texture a staging cannot copy with.

use super::*;

use crate::core::context::TextureAccessLeft;
use crate::core::rhi::GpuQueueSubmissionsSnapshot;

impl GpuContext {
    /// Record + submit one staging copy of `touched`, and answer it as
    /// `answered` asks where everything reading after it learns when it is
    /// done without its wait; otherwise wait (bounded) for it to land first.
    ///
    /// The copy is recorded, takes its values and is submitted under the lock
    /// every batch of passes submits under, so the layout it transitions from
    /// is the one the batches before it left, and the value it signals on a
    /// surface's completion timeline rises in the queue's order with theirs.
    /// The staging's own timeline value is drawn and submitted under the
    /// recorder lock (strictly-increasing timeline values), and any record
    /// failure aborts the recording — a recorder left mid-recording refuses
    /// every later `begin`, which would brick this surface's export for the
    /// life of the cache entry. The staging and `touched` are held until the
    /// copy completes, as what a batch of passes reads is.
    pub(super) fn submit_staging_copy(
        &self,
        staging: &Arc<SurfaceExportStaging>,
        surface_id: &str,
        holds_after_this_copy: FrameThisStagingHoldsAfterTheCopy<'_>,
        touched: SurfaceAStagingCopyTouches,
        answered: StagingCopyAnswered,
        record_copy: impl FnOnce(
            &mut RhiCommandRecorder,
        ) -> Result<Option<TextureLayoutSettledByThisCopy>>,
    ) -> Result<StagingCopyAnswer> {
        self.let_go_of_pass_list_holds_whose_submission_completed();
        let mut submission = staging.refill_submission.lock();
        submission.recorder.begin()?;
        let signal_value = submission.next_signal_value;
        let (texture_layout_settled_by_this_copy, (), noted) = self
            .submit_a_write_outside_a_pass_list(
                &mut *submission,
                touched.completion_timeline().as_slice(),
                |submission, writes| {
                    record_copy(&mut submission.recorder).and_then(|settled| {
                        touched.note_as_a_batch_notes_it(writes).map(|()| settled)
                    })
                },
                Some((staging.refill_done_timeline.as_ref(), signal_value)),
                |submission, _settled, wait_and_signals| {
                    submission
                        .recorder
                        .host_inner_mut()
                        .submit_waiting_and_signaling_timelines(
                            wait_and_signals.wait,
                            wait_and_signals.signals,
                        )?;
                    submission.next_signal_value += 1;
                    // Under the recorder guard, with the submit that made it true:
                    // the guard serializes submission order, and these copies
                    // retire in that order on the one queue. Recorded outside it,
                    // two refills of the same slot at different generations could
                    // land their copies in one order and their bookkeeping in the
                    // other — leaving the staging holding one frame while the field
                    // named another, which is the write the frame check exists to
                    // refuse.
                    if let FrameThisStagingHoldsAfterTheCopy::TheFrameJustReadIn(surface_id) =
                        holds_after_this_copy
                    {
                        *staging.frame_last_read_into_this_staging.lock() =
                            Some(surface_id.to_string());
                    }
                    Ok(())
                },
                |settled, ()| {
                    if let Some(settled) = settled {
                        settled
                            .registration
                            .note_the_access_a_copy_of_its_first_level_left(
                                TextureAccessLeft::visible_to_every_later_command(
                                    settled.settled_layout,
                                ),
                                settled.wrote_the_texture,
                            );
                    }
                },
            )
            // A copy refused anywhere after the recorder began, before its
            // noting ran included, abandons the recording, so the next copy
            // through this staging begins clean.
            .inspect_err(|_| submission.recorder.abort_recording())?;
        let completion_value_of_the_texture = touched
            .registered_texture()
            .and_then(|registration| noted.completion_value_signaled_for(registration));
        let this_staging_copy_on_its_queue =
            GpuQueueSubmissionsSnapshot::of_vulkan_queue_submissions(
                submission.recorder.latest_submission(),
            );
        self.hold_until_the_submission_completes(
            this_staging_copy_on_its_queue,
            Box::new((Arc::clone(staging), touched)),
        );
        drop(submission);
        let answered_at_its_submit = answered
            == StagingCopyAnswered::AtItsSubmitWhereItsReadersWaitOnTimelines
            && staging.refill_done_timeline_crosses_processes
            && noted.its_readers_learn_when_it_is_done_without_its_wait();
        if !answered_at_its_submit {
            let the_refills_bound_ends_at = std::time::Instant::now()
                + std::time::Duration::from_nanos(STAGING_REFILL_WAIT_TIMEOUT_NS);
            staging
                .refill_done_timeline
                .wait(signal_value, STAGING_REFILL_WAIT_TIMEOUT_NS)?;
            self.wait_for_a_staging_copy_on_its_queue(
                &this_staging_copy_on_its_queue,
                the_refills_bound_ends_at,
            )?;
            self.let_go_of_pass_list_holds_whose_submission_completed();
        }
        if let Some(settled) = &texture_layout_settled_by_this_copy {
            self.publish_the_layout_a_staging_copy_settled(surface_id, settled);
        }
        Ok(StagingCopyAnswer {
            value_another_process_waits_for: staging
                .refill_done_timeline_crosses_processes
                .then_some(signal_value),
            texture_after_the_copy: texture_layout_settled_by_this_copy.as_ref().map(|settled| {
                TextureAfterAStagingCopy {
                    layout: settled.settled_layout,
                    completion_value: completion_value_of_the_texture,
                }
            }),
        })
    }

    /// Block until the staging copy `this_staging_copy_on_its_queue` names has
    /// completed on its queue's completion timeline, the one its hold is let
    /// go of by. That timeline is signaled after the staging's own in the same
    /// submit, and a driver may wake a host waiting on the staging's between
    /// the two, which would leave the hold, and the frame the copy read, held
    /// past the answer. Waits only what is left of the refill's one bound,
    /// which ends at `the_refills_bound_ends_at`, and is refused by name past
    /// it, as the staging's own wait is, with the hold kept until the copy
    /// completes.
    pub(super) fn wait_for_a_staging_copy_on_its_queue(
        &self,
        this_staging_copy_on_its_queue: &GpuQueueSubmissionsSnapshot,
        the_refills_bound_ends_at: std::time::Instant,
    ) -> Result<()> {
        let time_left_of_the_refills_bound =
            the_refills_bound_ends_at.saturating_duration_since(std::time::Instant::now());
        if self.device.wait_for_every_queue_submission_in_snapshot(
            this_staging_copy_on_its_queue,
            time_left_of_the_refills_bound,
        )? {
            return Ok(());
        }
        Err(Error::GpuError(format!(
            "a staging copy did not complete on its queue within the refill's bound of {:?}",
            std::time::Duration::from_nanos(STAGING_REFILL_WAIT_TIMEOUT_NS)
        )))
    }

    /// Publish the layout a copy left a registered texture in to the
    /// surface-share service, so the next reader in another process acquires
    /// it from that layout; a surface the service does not hold is
    /// in-process only and is skipped.
    fn publish_the_layout_a_staging_copy_settled(
        &self,
        surface_id: &str,
        settled: &TextureLayoutSettledByThisCopy,
    ) {
        if let Some(surface_store) = self.surface_store()
            && let Err(publish_failure) =
                surface_store.update_image_layout(surface_id, settled.settled_layout)
        {
            tracing::debug!(
                "the layout a staging copy left surface {surface_id} in was not published to \
                 surface-share: {publish_failure}"
            );
        }
    }

    /// Refuse a surface whose pool slot this staging was not opened for.
    pub(super) fn refuse_a_surface_this_staging_does_not_export(
        staging: &SurfaceExportStaging,
        surface_id: &str,
    ) -> Result<()> {
        if crate::core::rhi::pool_slot_key_of_surface_id(surface_id) != staging.source_surface_key {
            return Err(Error::GpuError(format!(
                "surface {surface_id} is not the surface this {} export staging was opened for \
                 ({}); the staged copy would carry another surface's pixels",
                staging.residency, staging.source_surface_key
            )));
        }
        Ok(())
    }

    /// Refuse a registered texture this staging cannot legally copy with
    /// in `direction` — the guard both texture-arm copies share, run
    /// against the freshly resolved registration so a rotating producer's
    /// re-registration is judged, never a snapshot.
    ///
    /// Three refusals, in order of severity: an image whose usage forbids
    /// the copy (recording it anyway is a Vulkan spec violation the
    /// driver never reports); a format change (two same-size formats
    /// would silently swap channels); a geometry change (the staging is
    /// sized for the old extent).
    pub(super) fn refuse_a_texture_this_staging_cannot_copy_with(
        staging: &SurfaceExportStaging,
        surface_named: &str,
        texture: &crate::core::rhi::Texture,
        direction: SurfaceExportStagingTextureCopyDirection,
    ) -> Result<()> {
        let copy_is_legal = match direction {
            SurfaceExportStagingTextureCopyDirection::RefillIntoStaging => {
                texture.supports_transfer_read()
            }
            SurfaceExportStagingTextureCopyDirection::WriteBackIntoSurface => {
                texture.supports_transfer_write()
            }
        };
        if !copy_is_legal {
            let missing_usage = match direction {
                SurfaceExportStagingTextureCopyDirection::RefillIntoStaging => "copy_src",
                SurfaceExportStagingTextureCopyDirection::WriteBackIntoSurface => "copy_dst",
            };
            return Err(Error::GpuError(format!(
                "surface {surface_named}'s texture was allocated without {missing_usage:?} \
                 usage, so no copy may touch it — acquire the texture with that usage to \
                 export it"
            )));
        }
        let export_pixel_format = export_pixel_shape_for_texture(texture.format())?;
        // Format identity, not just byte size: two 4-byte formats (RGBA
        // vs BGRA) match on size, and staging the bytes of one under the
        // label of the other swaps channels.
        let staged_extent = match staging.pixel_extent {
            Some(staged_extent) if staged_extent.pixel_format == export_pixel_format => {
                staged_extent
            }
            _ => {
                return Err(Error::GpuError(format!(
                    "surface {surface_named} was re-registered as {:?}; {} presents {:?} — {}",
                    export_pixel_format,
                    direction.staged_subject(),
                    staging.pixel_format(),
                    direction.remedy(),
                )));
            }
        };
        let export_bytes_per_pixel = export_bytes_per_pixel_for_pixel_format(export_pixel_format)?;
        if u64::from(texture.width())
            * u64::from(texture.height())
            * u64::from(export_bytes_per_pixel)
            != staging.staging_byte_size
        {
            return Err(Error::GpuError(format!(
                "surface {surface_named} was re-registered with different geometry ({}x{}); {} \
                 is sized for {}x{} — {}",
                texture.width(),
                texture.height(),
                direction.staged_subject(),
                staged_extent.width,
                staged_extent.height,
                direction.remedy(),
            )));
        }
        Ok(())
    }
}
