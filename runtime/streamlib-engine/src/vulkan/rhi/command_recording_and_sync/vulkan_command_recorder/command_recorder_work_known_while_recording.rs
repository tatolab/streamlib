// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a recorder's recordings are known to have the card do as they are recorded, with no count
//! read back from it: what they upload, and what they build for rays to meet.

use super::*;
use streamlib_runtime_client_contract::local_api_wire_contract::WorkOfAGraphicsPass;

/// Work known as it is recorded.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct WorkKnownWhileRecording {
    /// How many bytes it copies from memory the processor writes into the card's own.
    pub(crate) bytes_uploaded: u64,
    /// Of the structures rays are traced through, those built from nothing.
    pub(crate) triangles_built_for_rays: u64,
    /// Those whose structure is kept and moved to where they are now.
    pub(crate) triangles_refitted_for_rays: u64,
    pub(crate) instances_placed_for_rays: u64,
}

impl WorkKnownWhileRecording {
    pub(crate) fn upload_of(bytes: u64) -> Self {
        Self {
            bytes_uploaded: bytes,
            ..Self::default()
        }
    }

    /// The work of the build `geometry_info` describes, over `primitives` triangles or instances.
    pub(crate) fn acceleration_structure_build_of(
        geometry_info: &vk::AccelerationStructureBuildGeometryInfoKHR,
        primitives: u32,
    ) -> Self {
        let mut work = Self::default();
        let built = if geometry_info.type_ == vk::AccelerationStructureTypeKHR::TOP_LEVEL {
            &mut work.instances_placed_for_rays
        } else if geometry_info.mode == vk::BuildAccelerationStructureModeKHR::UPDATE {
            &mut work.triangles_refitted_for_rays
        } else {
            &mut work.triangles_built_for_rays
        };
        *built = primitives.into();
        work
    }

    /// `work` with this said in it; what there is none of is left as it was.
    pub(crate) fn said_in(self, work: WorkOfAGraphicsPass) -> WorkOfAGraphicsPass {
        let some = |count: u64, before: Option<u64>| (count > 0).then_some(count).or(before);
        WorkOfAGraphicsPass {
            bytes_uploaded: some(self.bytes_uploaded, work.bytes_uploaded),
            triangles_built_for_rays: some(
                self.triangles_built_for_rays,
                work.triangles_built_for_rays,
            ),
            triangles_refitted_for_rays: some(
                self.triangles_refitted_for_rays,
                work.triangles_refitted_for_rays,
            ),
            instances_placed_for_rays: some(
                self.instances_placed_for_rays,
                work.instances_placed_for_rays,
            ),
            ..work
        }
    }
}

impl std::iter::Sum for WorkKnownWhileRecording {
    fn sum<Works: Iterator<Item = Self>>(works: Works) -> Self {
        works.fold(Self::default(), |all, one| Self {
            bytes_uploaded: all.bytes_uploaded + one.bytes_uploaded,
            triangles_built_for_rays: all.triangles_built_for_rays + one.triangles_built_for_rays,
            triangles_refitted_for_rays: all.triangles_refitted_for_rays
                + one.triangles_refitted_for_rays,
            instances_placed_for_rays: all.instances_placed_for_rays
                + one.instances_placed_for_rays,
        })
    }
}

/// The work known of a recorder's recordings, up to each mark and after the last.
#[derive(Debug, Default)]
pub(super) struct WorkKnownOfARecorder {
    since_the_last_mark: WorkKnownWhileRecording,
    /// Between each mark of the recording and the one before it.
    before_each_mark: Vec<WorkKnownWhileRecording>,
    /// The same of the latest submission the queue accepted.
    before_each_mark_of_the_latest_submission: Vec<WorkKnownWhileRecording>,
}

impl WorkKnownOfARecorder {
    pub(super) fn begin_a_recording(&mut self) {
        self.since_the_last_mark = WorkKnownWhileRecording::default();
        self.before_each_mark.clear();
    }

    pub(super) fn add(&mut self, work: WorkKnownWhileRecording) {
        self.since_the_last_mark = [self.since_the_last_mark, work].into_iter().sum();
    }

    pub(super) fn of_the_recording(&self) -> WorkKnownWhileRecording {
        self.before_each_mark
            .iter()
            .copied()
            .chain([self.since_the_last_mark])
            .sum()
    }

    /// Called as a mark is written into the recording.
    pub(super) fn mark(&mut self) {
        self.before_each_mark
            .push(std::mem::take(&mut self.since_the_last_mark));
    }

    /// Called once the queue has accepted the recording.
    pub(super) fn note_the_submission(&mut self) {
        std::mem::swap(
            &mut self.before_each_mark_of_the_latest_submission,
            &mut self.before_each_mark,
        );
    }
}

impl RhiCommandRecorderInner {
    /// What each pass of the latest submission did, in the order marked: what was known of it as it
    /// was recorded, and what the GPU counted in it where it counts. Empty where neither says
    /// anything.
    pub(crate) fn work_of_each_pass_of_the_latest_submission(&self) -> Vec<WorkOfAGraphicsPass> {
        let mut works = self.work_counted_in_the_latest_submission();
        let known = &self.work_known.before_each_mark_of_the_latest_submission;
        if known.iter().any(|known| *known != Default::default()) {
            works.resize(known.len().max(works.len()), Default::default());
            for (work, known) in works.iter_mut().zip(known) {
                *work = known.said_in(*work);
            }
        }
        works
    }
}
