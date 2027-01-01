// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The parts a mesh is drawn in: the faces each `GeomSubset` of its `materialBind` family holds,
//! which a material of their own is bound to, and the faces none of them holds, which take the
//! mesh's own.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::sync::Arc;

use openusd::{sdf, tf, usd};

use super::built_in_shapes::BuiltInShape;
use super::{array_of, meshes_in_instances, value_of};
use crate::scene_refusal::SceneRefusal;

/// The type of a prim naming some of the faces of the mesh above it.
const GEOM_SUBSET: &str = "GeomSubset";

/// The family of the subsets a material is bound to.
const MATERIAL_BIND_FAMILY: &str = "materialBind";

/// The parts one mesh is drawn in, numbered as `DrawnMesh::part` numbers them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct MeshParts {
    /// The name of the subset each part from 1 on draws the faces of.
    subsets: Vec<String>,
    /// The part each face is drawn in; empty for a mesh drawn whole.
    part_of_each_face: Vec<usize>,
}

impl MeshParts {
    /// The parts of the mesh `prim`. A face more than one subset holds is the first's, and an
    /// index past the mesh's faces is passed over.
    fn of(prim: &usd::Prim) -> Result<Self, SceneRefusal> {
        let mut parts = Self::default();
        // A subset names faces a prim authors, and one of USD's own shapes authors none.
        if BuiltInShape::of(prim)?.is_some() {
            return Ok(parts);
        }
        for child in prim
            .filtered_children(usd::PrimPredicate::DEFAULT_PROXIES)
            .map_err(SceneRefusal::stage)?
        {
            let type_name = child.type_name().map_err(SceneRefusal::stage)?;
            if type_name.as_ref().map(tf::Token::as_str) != Some(GEOM_SUBSET)
                || !binds_a_material_to_faces(&child)
            {
                continue;
            }
            if parts.subsets.is_empty() {
                parts.part_of_each_face = vec![0; array_of::<i32>(prim, "faceVertexCounts").len()];
            }
            parts.subsets.push(name_of(child.path()));
            for face in array_of::<i32>(&child, "indices") {
                if let Ok(face) = usize::try_from(face)
                    && let Some(part) = parts.part_of_each_face.get_mut(face)
                    && *part == 0
                {
                    *part = parts.subsets.len();
                }
            }
        }
        Ok(parts)
    }

    /// How many parts there are, one that holds no face included.
    pub(super) fn count(&self) -> usize {
        self.subsets.len() + 1
    }

    /// The part `face` is drawn in.
    pub(super) fn part_of(&self, face: usize) -> usize {
        self.part_of_each_face
            .get(face)
            .copied()
            .unwrap_or_default()
    }

    /// Each part that holds a face, so no material only an empty one is bound to is read.
    pub(super) fn drawn(&self) -> Vec<usize> {
        if self.subsets.is_empty() {
            return vec![0];
        }
        let mut holds_a_face = vec![false; self.count()];
        for &part in &self.part_of_each_face {
            holds_a_face[part] = true;
        }
        (0..self.count())
            .filter(|&part| holds_a_face[part])
            .collect()
    }

    /// The path of the prim the material of `part` is bound at, of the mesh at `mesh`.
    pub(super) fn bound_at(
        &self,
        stage: &usd::Stage,
        mesh: &sdf::Path,
        part: usize,
    ) -> Result<sdf::Path, SceneRefusal> {
        let Some(subset) = part.checked_sub(1).and_then(|at| self.subsets.get(at)) else {
            return Ok(mesh.clone());
        };
        let subset = stage
            .prim(format!("{mesh}/{subset}").as_str())
            .map_err(SceneRefusal::stage)?;
        Ok(subset.path().clone())
    }
}

/// The parts of the mesh `prim`, taken from `held`, or read into it where it holds none for the
/// mesh, or for one its instances share.
pub(super) fn parts_of(
    prim: &usd::Prim,
    held: &mut HashMap<String, Arc<MeshParts>>,
) -> Result<Arc<MeshParts>, SceneRefusal> {
    Ok(match held.entry(meshes_in_instances::shared_path(prim)?) {
        Entry::Occupied(entry) => Arc::clone(entry.get()),
        Entry::Vacant(entry) => Arc::clone(entry.insert(Arc::new(MeshParts::of(prim)?))),
    })
}

/// Whether `subset` holds faces, as one naming no element type does, of the family a material is
/// bound to.
fn binds_a_material_to_faces(subset: &usd::Prim) -> bool {
    let named = |attribute: &str| value_of::<tf::Token>(subset, attribute);
    named("familyName").is_some_and(|family| family.as_str() == MATERIAL_BIND_FAMILY)
        && named("elementType").is_none_or(|element| element.as_str() == "face")
}

/// The last name of `path`.
fn name_of(path: &sdf::Path) -> String {
    let path = path.as_str();
    path.rsplit_once('/')
        .map_or(path, |(_, name)| name)
        .to_owned()
}
