// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a pass was given and what the graphics card counted in it, each count by itself.

use streamlib_runtime_client_contract::local_api_wire_contract::WorkOfAGraphicsPass;

use super::one_block_of_a_saved_recording::median_of;

/// One count of a [`WorkOfAGraphicsPass`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum CountOfAPass {
    Draws,
    Instances,
    PictureWidth,
    PictureHeight,
    Vertices,
    Triangles,
    TrianglesAfterClipping,
    PixelShaderRuns,
    Dispatches,
    Workgroups,
    ComputeShaderRuns,
    RaysTraced,
    BytesUploaded,
    TrianglesBuiltForRays,
    TrianglesRefittedForRays,
    InstancesPlacedForRays,
}

impl CountOfAPass {
    pub(super) const ALL: [Self; 16] = [
        Self::Draws,
        Self::Instances,
        Self::PictureWidth,
        Self::PictureHeight,
        Self::Vertices,
        Self::Triangles,
        Self::TrianglesAfterClipping,
        Self::PixelShaderRuns,
        Self::Dispatches,
        Self::Workgroups,
        Self::ComputeShaderRuns,
        Self::RaysTraced,
        Self::BytesUploaded,
        Self::TrianglesBuiltForRays,
        Self::TrianglesRefittedForRays,
        Self::InstancesPlacedForRays,
    ];

    /// The words a recording's file states it by.
    pub(super) fn words(self) -> &'static str {
        match self {
            Self::Draws => "draws",
            Self::Instances => "instances",
            Self::PictureWidth => "picture_width",
            Self::PictureHeight => "picture_height",
            Self::Vertices => "vertices",
            Self::Triangles => "triangles",
            Self::TrianglesAfterClipping => "triangles_after_clipping",
            Self::PixelShaderRuns => "pixel_shader_runs",
            Self::Dispatches => "dispatches",
            Self::Workgroups => "workgroups",
            Self::ComputeShaderRuns => "compute_shader_runs",
            Self::RaysTraced => "rays_traced",
            Self::BytesUploaded => "bytes_uploaded",
            Self::TrianglesBuiltForRays => "triangles_built_for_rays",
            Self::TrianglesRefittedForRays => "triangles_refitted_for_rays",
            Self::InstancesPlacedForRays => "instances_placed_for_rays",
        }
    }

    pub(super) fn of(self, work: &WorkOfAGraphicsPass) -> Option<u64> {
        let mut work = *work;
        *self.place_in(&mut work)
    }

    pub(super) fn place_in(self, work: &mut WorkOfAGraphicsPass) -> &mut Option<u64> {
        match self {
            Self::Draws => &mut work.draws,
            Self::Instances => &mut work.instances,
            Self::PictureWidth => &mut work.picture_width,
            Self::PictureHeight => &mut work.picture_height,
            Self::Vertices => &mut work.vertices,
            Self::Triangles => &mut work.triangles,
            Self::TrianglesAfterClipping => &mut work.triangles_after_clipping,
            Self::PixelShaderRuns => &mut work.pixel_shader_runs,
            Self::Dispatches => &mut work.dispatches,
            Self::Workgroups => &mut work.workgroups,
            Self::ComputeShaderRuns => &mut work.compute_shader_runs,
            Self::RaysTraced => &mut work.rays_traced,
            Self::BytesUploaded => &mut work.bytes_uploaded,
            Self::TrianglesBuiltForRays => &mut work.triangles_built_for_rays,
            Self::TrianglesRefittedForRays => &mut work.triangles_refitted_for_rays,
            Self::InstancesPlacedForRays => &mut work.instances_placed_for_rays,
        }
    }

    /// This count of two passes taken as one: a size only where all that draw have the same.
    fn of_both(self, one: &WorkOfAGraphicsPass, other: &WorkOfAGraphicsPass) -> Option<u64> {
        let (of_one, of_other) = (self.of(one), self.of(other));
        match self {
            // Passes that draw and have no size are some taken as one whose sizes differ.
            Self::PictureWidth | Self::PictureHeight => match (one.draws, other.draws) {
                (Some(_), Some(_)) => of_one.filter(|_| of_one == of_other),
                (Some(_), None) => of_one,
                (None, _) => of_other,
            },
            _ => match (of_one, of_other) {
                (Some(of_one), Some(of_other)) => Some(of_one.saturating_add(of_other)),
                (of_one, of_other) => of_one.or(of_other),
            },
        }
    }
}

/// The work of two passes taken as one.
pub(super) fn work_of_both(
    one: &WorkOfAGraphicsPass,
    other: &WorkOfAGraphicsPass,
) -> WorkOfAGraphicsPass {
    let mut both = WorkOfAGraphicsPass::default();
    for count in CountOfAPass::ALL {
        *count.place_in(&mut both) = count.of_both(one, other);
    }
    both
}

/// The middle one of each count of `works`, those without it left out; `None` for no works.
pub(super) fn median_work_of<'works>(
    works: impl Iterator<Item = &'works WorkOfAGraphicsPass> + Clone,
) -> Option<WorkOfAGraphicsPass> {
    works.clone().next()?;
    let mut median = WorkOfAGraphicsPass::default();
    for count in CountOfAPass::ALL {
        let mut counted: Vec<_> = works.clone().filter_map(|work| count.of(work)).collect();
        *count.place_in(&mut median) = (!counted.is_empty()).then(|| median_of(&mut counted));
    }
    Some(median)
}
