// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What the graphics card counted of each mesh in each pass of a recording that asks for it, added
//! up as it records and kept beside its file.

use std::collections::HashMap;
use std::sync::Arc;

use streamlib_runtime_client_contract::local_api_wire_contract::{
    TotalOfARecordedMesh, TotalRecordedMeshesToolResult, WorkOfAGraphicsPass,
};

use super::SavedPerformanceRecordings;
use super::performance_recorder_of_one_project::{NodeOfARow, RowOfANodeInRecordings};
use super::questions_of_a_saved_recording::how_many_rows_to_answer;
use crate::core::{Error, Result};
use crate::vulkan::rhi::MeshCountedInAPass;

/// What a recording counts of the graphics card's work, which slows the card.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GraphicsWorkToCount {
    #[default]
    Nothing,
    EachPass,
    /// Each pass, and each mesh it draws by itself, which draws in more parts what one draw drew.
    EachPassAndMesh,
}

impl GraphicsWorkToCount {
    /// What a request that asks for the two counts.
    pub fn asked_for(count_graphics_work: bool, count_each_mesh: bool) -> Self {
        match (count_graphics_work, count_each_mesh) {
            (_, true) => Self::EachPassAndMesh,
            (true, false) => Self::EachPass,
            (false, false) => Self::Nothing,
        }
    }
}

/// What was counted of one mesh in one pass, added up.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct CountedOfAMesh {
    counted_in_passes: u64,
    instances: u64,
    triangles: u64,
    triangles_after_clipping: u64,
    pixel_shader_runs: u64,
}

impl CountedOfAMesh {
    fn add(&mut self, work: &WorkOfAGraphicsPass) {
        self.counted_in_passes += 1;
        self.instances = self.instances.max(work.instances.unwrap_or(0));
        self.triangles += work.triangles.unwrap_or(0);
        self.triangles_after_clipping += work.triangles_after_clipping.unwrap_or(0);
        self.pixel_shader_runs += work.pixel_shader_runs.unwrap_or(0);
    }
}

/// What each pass of a row of a recording under way counted of each of its meshes so far, `None`
/// being what no mesh was named of.
#[derive(Debug, Default)]
pub(super) struct MeshesCountedSoFar {
    of_each_pass:
        HashMap<(RowOfANodeInRecordings, String), HashMap<Option<Arc<str>>, CountedOfAMesh>>,
}

impl MeshesCountedSoFar {
    /// Add `meshes`, each counted once, as the pass `name` of the node of `row` ran.
    pub(super) fn add_a_pass(
        &mut self,
        row: RowOfANodeInRecordings,
        name: &str,
        meshes: &[MeshCountedInAPass],
    ) {
        if meshes.is_empty() {
            return;
        }
        let of_the_pass = self.of_each_pass.entry((row, name.to_owned())).or_default();
        for mesh in meshes {
            match of_the_pass.get_mut(&mesh.name) {
                Some(counted) => counted.add(&mesh.work),
                None => {
                    let mut counted = CountedOfAMesh::default();
                    counted.add(&mesh.work);
                    of_the_pass.insert(mesh.name.clone(), counted);
                }
            }
        }
    }

    /// Each mesh in each pass, its node as `node_of_the_row` names it, those drawn with the most
    /// triangles for each run of the pixel shader first. Those of a pass in which it ran for
    /// nothing, as one that draws shadows, are last.
    pub(super) fn totals(
        self,
        node_of_the_row: impl Fn(RowOfANodeInRecordings) -> Option<NodeOfARow>,
    ) -> Vec<TotalOfARecordedMesh> {
        let mut totals: Vec<(bool, TotalOfARecordedMesh)> = self
            .of_each_pass
            .into_iter()
            .filter_map(|((row, pass), meshes)| {
                let node = node_of_the_row(row)?;
                let its_pixel_shader_ran =
                    meshes.values().any(|counted| counted.pixel_shader_runs > 0);
                Some(meshes.into_iter().map(move |(mesh, counted)| {
                    let total = TotalOfARecordedMesh {
                        mesh: mesh.map(|name| name.to_string()),
                        pass: pass.clone(),
                        node: node.row_name().to_owned(),
                        node_id: node.node_uuid.map(|uuid| uuid.to_string()),
                        counted_in_passes: counted.counted_in_passes,
                        instances: counted.instances,
                        triangles: counted.triangles,
                        triangles_after_clipping: counted.triangles_after_clipping,
                        pixel_shader_runs: counted.pixel_shader_runs,
                    };
                    (its_pixel_shader_ran, total)
                }))
            })
            .flatten()
            .collect();
        totals.sort_by(|(one_ran, one), (other_ran, other)| {
            other_ran
                .cmp(one_ran)
                .then_with(|| triangles_for_each_run(other).total_cmp(&triangles_for_each_run(one)))
                .then_with(|| other.triangles.cmp(&one.triangles))
                .then_with(|| {
                    (&one.node, &one.pass, &one.mesh).cmp(&(&other.node, &other.pass, &other.mesh))
                })
        });
        totals.into_iter().map(|(_, total)| total).collect()
    }
}

/// How many triangles were drawn of it for each run of the pixel shader: endless where it ran for
/// none of them, and fewer than any where none was drawn.
fn triangles_for_each_run(total: &TotalOfARecordedMesh) -> f64 {
    if total.triangles == 0 {
        return -1.0;
    }
    total.triangles as f64 / total.pixel_shader_runs as f64
}

impl SavedPerformanceRecordings {
    /// What was counted of each mesh in each pass of the recording `recording_id`: the `at_most`
    /// drawn with the most triangles for each run of the pixel shader, of the node `node` alone, by
    /// its path of names or its id, and of the pass `pass` alone, where they are said. Refused for a
    /// recording that counted no mesh by itself.
    pub fn totals_of_meshes(
        &self,
        recording_id: &str,
        node: Option<&str>,
        pass: Option<&str>,
        at_most: Option<u32>,
    ) -> Result<TotalRecordedMeshesToolResult> {
        let at_most = how_many_rows_to_answer(at_most)?;
        let _it_ended = self.path_of_one_that_ended(recording_id)?;
        let mut meshes = self.meshes_it_counted(recording_id)?.ok_or_else(|| {
            Error::Configuration(format!(
                "the recording `{recording_id}` counted no mesh by itself; one started with \
                 `count_each_mesh` does, on a card that counts"
            ))
        })?;
        meshes.retain(|total| {
            node.is_none_or(|node| total.node == node || total.node_id.as_deref() == Some(node))
                && pass.is_none_or(|pass| total.pass == pass)
        });
        let more = meshes.len() > at_most;
        meshes.truncate(at_most);
        Ok(TotalRecordedMeshesToolResult { meshes, more })
    }
}

#[cfg(test)]
mod tests;
