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
    VertexShaderRuns,
    Triangles,
    TrianglesAfterClipping,
    PixelShaderRuns,
    Dispatches,
    Workgroups,
    ComputeShaderRuns,
    RaysTraced,
    StructureTriangles,
    StructurePlacings,
    StructureBytes,
    StructureBoxesAround1000Points,
    StructureBoxesMetBy1000Rays,
    BytesUploaded,
    TrianglesBuiltForRays,
    TrianglesRefittedForRays,
    InstancesPlacedForRays,
}

impl CountOfAPass {
    pub(super) const ALL: [Self; 22] = [
        Self::Draws,
        Self::Instances,
        Self::PictureWidth,
        Self::PictureHeight,
        Self::Vertices,
        Self::VertexShaderRuns,
        Self::Triangles,
        Self::TrianglesAfterClipping,
        Self::PixelShaderRuns,
        Self::Dispatches,
        Self::Workgroups,
        Self::ComputeShaderRuns,
        Self::RaysTraced,
        Self::StructureTriangles,
        Self::StructurePlacings,
        Self::StructureBytes,
        Self::StructureBoxesAround1000Points,
        Self::StructureBoxesMetBy1000Rays,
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
            Self::VertexShaderRuns => "vertex_shader_runs",
            Self::Triangles => "triangles",
            Self::TrianglesAfterClipping => "triangles_after_clipping",
            Self::PixelShaderRuns => "pixel_shader_runs",
            Self::Dispatches => "dispatches",
            Self::Workgroups => "workgroups",
            Self::ComputeShaderRuns => "compute_shader_runs",
            Self::RaysTraced => "rays_traced",
            Self::StructureTriangles => "structure_triangles",
            Self::StructurePlacings => "structure_placings",
            Self::StructureBytes => "structure_bytes",
            Self::StructureBoxesAround1000Points => "structure_boxes_around_1000_points",
            Self::StructureBoxesMetBy1000Rays => "structure_boxes_met_by_1000_rays",
            Self::BytesUploaded => "bytes_uploaded",
            Self::TrianglesBuiltForRays => "triangles_built_for_rays",
            Self::TrianglesRefittedForRays => "triangles_refitted_for_rays",
            Self::InstancesPlacedForRays => "instances_placed_for_rays",
        }
    }

    /// Whether a pass that did none of it says nothing of it, in any recording.
    fn is_said_only_where_there_is_any(self) -> bool {
        matches!(
            self,
            Self::BytesUploaded
                | Self::TrianglesBuiltForRays
                | Self::TrianglesRefittedForRays
                | Self::InstancesPlacedForRays
        )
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
            Self::VertexShaderRuns => &mut work.vertex_shader_runs,
            Self::Triangles => &mut work.triangles,
            Self::TrianglesAfterClipping => &mut work.triangles_after_clipping,
            Self::PixelShaderRuns => &mut work.pixel_shader_runs,
            Self::Dispatches => &mut work.dispatches,
            Self::Workgroups => &mut work.workgroups,
            Self::ComputeShaderRuns => &mut work.compute_shader_runs,
            Self::RaysTraced => &mut work.rays_traced,
            Self::StructureTriangles => &mut work.structure_triangles,
            Self::StructurePlacings => &mut work.structure_placings,
            Self::StructureBytes => &mut work.structure_bytes,
            Self::StructureBoxesAround1000Points => &mut work.structure_boxes_around_1000_points,
            Self::StructureBoxesMetBy1000Rays => &mut work.structure_boxes_met_by_1000_rays,
            Self::BytesUploaded => &mut work.bytes_uploaded,
            Self::TrianglesBuiltForRays => &mut work.triangles_built_for_rays,
            Self::TrianglesRefittedForRays => &mut work.triangles_refitted_for_rays,
            Self::InstancesPlacedForRays => &mut work.instances_placed_for_rays,
        }
    }

    /// This count of two passes taken as one: a size only where all that draw have the same, and what
    /// is said of a structure only where all that trace rays say the same.
    fn of_both(self, one: &WorkOfAGraphicsPass, other: &WorkOfAGraphicsPass) -> Option<u64> {
        let (of_one, of_other) = (self.of(one), self.of(other));
        // Passes that have some and say nothing are some taken as one that say otherwise.
        let where_all_say_the_same = |one: Option<u64>, other: Option<u64>| match (one, other) {
            (Some(_), Some(_)) => of_one.filter(|_| of_one == of_other),
            (Some(_), None) => of_one,
            (None, _) => of_other,
        };
        match self {
            Self::PictureWidth | Self::PictureHeight => {
                where_all_say_the_same(one.draws, other.draws)
            }
            Self::StructureTriangles
            | Self::StructurePlacings
            | Self::StructureBytes
            | Self::StructureBoxesAround1000Points
            | Self::StructureBoxesMetBy1000Rays => {
                where_all_say_the_same(one.rays_traced, other.rays_traced)
            }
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

/// Each count of `works` added up, the sizes of their pictures and of the structures their rays were
/// traced through left out; `None` for no works.
pub(super) fn work_in_all_of<'works>(
    works: impl Iterator<Item = &'works WorkOfAGraphicsPass>,
) -> Option<WorkOfAGraphicsPass> {
    let together = works
        .copied()
        .reduce(|one, other| work_of_both(&one, &other))?;
    Some(WorkOfAGraphicsPass {
        picture_width: None,
        picture_height: None,
        structure_triangles: None,
        structure_placings: None,
        structure_bytes: None,
        structure_boxes_around_1000_points: None,
        structure_boxes_met_by_1000_rays: None,
        ..together
    })
}

/// How many pixels the picture a pass's pixel shader ran for has; `None` for one that ran none, or
/// where several taken as one drew into pictures of different sizes.
pub(super) fn pixels_drawn_into(work: &WorkOfAGraphicsPass) -> Option<u64> {
    work.pixel_shader_runs?;
    Some(work.picture_width?.saturating_mul(work.picture_height?))
}

/// The middle one of how often the pixel shader ran for each million pixels it could have, of
/// `(runs, pixels)`; `None` where no two are both known.
pub(super) fn median_pixel_shader_runs_for_each_million_pixels(
    runs_and_pixels: impl Iterator<Item = (Option<u64>, Option<u64>)>,
) -> Option<u64> {
    let mut counted: Vec<_> = runs_and_pixels
        .filter_map(|(runs, pixels)| runs?.saturating_mul(1_000_000).checked_div(pixels?))
        .collect();
    (!counted.is_empty()).then(|| median_of(&mut counted))
}

/// The middle one of each count of `works`, the work of those of `how_many` passes or ticks that
/// say any; `None` for no works. Of what a pass says only where it did any, the others did none; one
/// without another count is left out of it.
pub(super) fn median_work_of<'works>(
    works: impl Iterator<Item = &'works WorkOfAGraphicsPass> + Clone,
    how_many: usize,
) -> Option<WorkOfAGraphicsPass> {
    works.clone().next()?;
    let mut median = WorkOfAGraphicsPass::default();
    for count in CountOfAPass::ALL {
        let mut counted: Vec<_> = works.clone().filter_map(|work| count.of(work)).collect();
        if !counted.is_empty() && count.is_said_only_where_there_is_any() {
            counted.resize(how_many.max(counted.len()), 0);
        }
        *count.place_in(&mut median) = (!counted.is_empty()).then(|| median_of(&mut counted));
    }
    Some(median)
}
