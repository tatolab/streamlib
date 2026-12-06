// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A glTF mesh's morph targets as UsdSkel blend shapes: each primitive's targets as
//! `BlendShape` prims under its `Mesh`, named on it by `skel:blendShapes` and bound by
//! `skel:blendShapeTargets`, and each target's weight as a `blendShape:` attribute of the node
//! that holds the mesh, which a wire drives.

use std::collections::HashSet;
use std::fmt::Write as _;

use super::{UsdaLayer, unique_prim_name};

/// The namespace of the attribute a blend shape's weight is read from, and a wire drives, on
/// the prim that holds its mesh or one above it: `blendShape:jawOpen`.
pub const BLEND_SHAPE_WEIGHT_NAMESPACE: &str = "blendShape";

/// The name each of `mesh`'s morph targets is given: the one its extras' `targetNames` gives
/// it, as a USD identifier, or `target_<index>`, unique among the mesh's targets.
pub(super) fn target_names(mesh: &gltf::Mesh) -> Vec<String> {
    let target_count = mesh
        .primitives()
        .map(|primitive| primitive.morph_targets().len())
        .max()
        .unwrap_or(0);
    let named: Vec<String> = mesh
        .extras()
        .as_ref()
        .and_then(|extras| serde_json::from_str::<serde_json::Value>(extras.get()).ok())
        .and_then(|extras| {
            extras.get("targetNames")?.as_array().map(|names| {
                names
                    .iter()
                    .map(|name| name.as_str().unwrap_or_default().to_owned())
                    .collect()
            })
        })
        .unwrap_or_default();
    let mut taken = HashSet::new();
    (0..target_count)
        .map(|index| {
            let name = named.get(index).map(String::as_str);
            unique_prim_name(name, "target", index, &mut taken)
        })
        .collect()
}

impl UsdaLayer {
    /// The weight of each of a node's mesh's morph targets as a `blendShape:` attribute at
    /// `depth`: the node's own weights, the mesh's where the node gives none, or 0.
    pub(super) fn write_blend_shape_weights(
        &mut self,
        node: &gltf::Node,
        mesh: &gltf::Mesh,
        names: &[String],
        depth: usize,
    ) {
        let weights = node
            .weights()
            .or_else(|| mesh.weights())
            .unwrap_or_default();
        for (index, name) in names.iter().enumerate() {
            let weight = weights.get(index).copied().unwrap_or(0.0);
            self.line(
                depth,
                format_args!("float {BLEND_SHAPE_WEIGHT_NAMESPACE}:{name} = {weight}"),
            );
        }
    }

    /// The morph targets of the primitive `reader` reads, written into the body of its `Mesh`
    /// at `mesh_path`, `depth` deep: its `skel:blendShapes`, `skel:blendShapeTargets`, and a
    /// `BlendShape` child holding each target's offsets and normal offsets for its
    /// `point_count` points.
    pub(super) fn write_blend_shapes<'a, 's, F>(
        &mut self,
        reader: &gltf::mesh::Reader<'a, 's, F>,
        names: &[String],
        mesh_path: &str,
        point_count: usize,
        depth: usize,
    ) -> Result<(), String>
    where
        F: Clone + Fn(gltf::Buffer<'a>) -> Option<&'s [u8]>,
    {
        let targets: Vec<_> = reader.read_morph_targets().zip(names).collect();
        if targets.is_empty() {
            return Ok(());
        }
        self.list(
            depth,
            "uniform token[] skel:blendShapes",
            ['[', ']'],
            &targets,
            |text, (_, name)| {
                let _ = write!(text, "\"{name}\"");
            },
        );
        self.list(
            depth,
            "rel skel:blendShapeTargets",
            ['[', ']'],
            &targets,
            |text, (_, name)| {
                let _ = write!(text, "<{mesh_path}/{name}>");
            },
        );
        for ((positions, normals, _), name) in targets {
            let offsets = per_point(positions.map(Iterator::collect), point_count, name)?;
            let normal_offsets = per_point(normals.map(Iterator::collect), point_count, name)?;
            self.prim("BlendShape", name, depth, |layer| {
                let inner = depth + 1;
                layer.list(
                    inner,
                    "uniform vector3f[] offsets",
                    ['[', ']'],
                    &offsets,
                    vector,
                );
                if normal_offsets.iter().any(|offset| *offset != [0.0; 3]) {
                    layer.list(
                        inner,
                        "uniform vector3f[] normalOffsets",
                        ['[', ']'],
                        &normal_offsets,
                        vector,
                    );
                }
                Ok(())
            })?;
        }
        Ok(())
    }
}

fn vector(text: &mut String, [x, y, z]: &[f32; 3]) {
    let _ = write!(text, "({x}, {y}, {z})");
}

/// A target's offsets, one for each of the primitive's `point_count` points: zero where the
/// target moves none.
fn per_point(
    offsets: Option<Vec<[f32; 3]>>,
    point_count: usize,
    name: &str,
) -> Result<Vec<[f32; 3]>, String> {
    let Some(offsets) = offsets else {
        return Ok(vec![[0.0; 3]; point_count]);
    };
    if offsets.len() != point_count {
        return Err(format!(
            "its morph target {name} has {} offsets for a primitive of {point_count} points",
            offsets.len()
        ));
    }
    Ok(offsets)
}
