// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A glTF file's skins as UsdSkel skeletons: each skin a `Skeleton` prim under the scene's root
//! whose joints are its joint nodes, named by their paths below the root, with the bind
//! transform its inverse bind matrices give each and the rest transform its node hierarchy
//! gives each; and each skinned primitive's joints and weights as the `primvars:skel:`
//! primvars of its `Mesh`, bound to its skin's skeleton.
//!
//! USD multiplies a row vector on the left, and writes a matrix row by row: glTF's column-major
//! matrices are USD's, column for row.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use openusd::gf::Mat4d;

use super::{GLTF_SCENE_ROOT_PRIM, UsdaLayer, unique_prim_name};

/// How many joints a glTF primitive's one set of `JOINTS_0` and `WEIGHTS_0` names each point.
const INFLUENCES_PER_POINT: usize = 4;

/// glTF's column-major matrix as USD's.
fn usd_matrix(columns: [[f32; 4]; 4]) -> Mat4d {
    Mat4d::from(columns.map(|column| column.map(f64::from)))
}

/// Where each skin's skeleton is written, and what the node hierarchy is: each node's parent
/// and the transform it composes to below the root.
#[derive(Default)]
pub(super) struct Skins {
    /// The path of each skin's `Skeleton` prim, by the skin's index.
    skeleton_paths: Vec<String>,
    /// Each node's parent, by index, for every node with one.
    parents: HashMap<usize, usize>,
    /// The transform each node composes to below the root, by index.
    worlds: HashMap<usize, Mat4d>,
}

impl Skins {
    /// The skins of `document`, each skeleton's name taken among the root's `root_names`
    /// before any node takes it.
    pub(super) fn of(
        document: &gltf::Document,
        scene: &gltf::Scene,
        root_names: &mut HashSet<String>,
    ) -> Self {
        let skeleton_paths = document
            .skins()
            .map(|skin| {
                let name = unique_prim_name(skin.name(), "Skeleton", skin.index(), root_names);
                format!("/{GLTF_SCENE_ROOT_PRIM}/{name}")
            })
            .collect();
        let mut skins = Self {
            skeleton_paths,
            ..Self::default()
        };
        if skins.skeleton_paths.is_empty() {
            return skins;
        }
        // A node visited twice, as a hierarchy that loops back on itself has, is the layer's
        // to refuse; here it is only not visited again.
        let mut unvisited: Vec<(gltf::Node, Mat4d)> =
            scene.nodes().map(|node| (node, Mat4d::IDENTITY)).collect();
        while let Some((node, parent_world)) = unvisited.pop() {
            if skins.worlds.contains_key(&node.index()) {
                continue;
            }
            let world = usd_matrix(node.transform().matrix()) * parent_world;
            skins.worlds.insert(node.index(), world);
            for child in node.children() {
                skins.parents.insert(child.index(), node.index());
                unvisited.push((child, world));
            }
        }
        skins
    }

    /// The path of the skeleton of the skin `skin`.
    pub(super) fn skeleton_path(&self, skin: &gltf::Skin) -> Option<&str> {
        self.skeleton_paths.get(skin.index()).map(String::as_str)
    }
}

impl UsdaLayer {
    /// Each of `document`'s skins as a `Skeleton` at `depth`, its joints named by the paths
    /// their nodes were written at, less the root's. Written after every node.
    pub(super) fn write_skeletons(
        &mut self,
        document: &gltf::Document,
        buffers: &[Cow<'_, [u8]>],
        depth: usize,
    ) -> Result<(), String> {
        let skins = std::mem::take(&mut self.skins);
        let node_paths = std::mem::take(&mut self.node_paths);
        let root = format!("/{GLTF_SCENE_ROOT_PRIM}/");
        for skin in document.skins() {
            let Some(path) = skins.skeleton_path(&skin) else {
                continue;
            };
            let name = path.rsplit('/').next().unwrap_or_default().to_owned();
            let joints: Vec<usize> = skin.joints().map(|joint| joint.index()).collect();
            let mut joint_names = Vec::with_capacity(joints.len());
            for joint in &joints {
                let joint_path = node_paths
                    .get(joint)
                    .and_then(|path| path.strip_prefix(&root))
                    .ok_or_else(|| {
                        format!("its skin {name} names node {joint}, which no scene holds")
                    })?;
                joint_names.push(joint_path.to_owned());
            }
            let inverse_binds: Vec<Mat4d> = skin
                .reader(|buffer| buffers.get(buffer.index()).map(|bytes| &**bytes))
                .read_inverse_bind_matrices()
                .map(|matrices| matrices.map(usd_matrix).collect())
                .unwrap_or_default();
            let binds: Vec<Mat4d> = (0..joints.len())
                .map(|index| {
                    inverse_binds
                        .get(index)
                        .map_or(Mat4d::IDENTITY, |inverse| inverse.inverse_or_max())
                })
                .collect();
            let world_of = |node: usize| skins.worlds.get(&node).copied().unwrap_or_default();
            // A joint's rest transform is relative to the nearest node above it that is a joint
            // too, or to the skeleton, at the root, where none is.
            let rests: Vec<Mat4d> = joints
                .iter()
                .map(|&joint| {
                    let parent_joint = std::iter::successors(skins.parents.get(&joint), |node| {
                        skins.parents.get(node)
                    })
                    .find(|node| joints.contains(node));
                    match parent_joint {
                        Some(&parent) => world_of(joint) * world_of(parent).inverse_or_max(),
                        None => world_of(joint),
                    }
                })
                .collect();
            self.prim("Skeleton", &name, depth, |layer| {
                let inner = depth + 1;
                layer.list(
                    inner,
                    "uniform token[] joints",
                    ['[', ']'],
                    &joint_names,
                    |text, joint| {
                        let _ = write!(text, "\"{joint}\"");
                    },
                );
                layer.list(
                    inner,
                    "uniform matrix4d[] bindTransforms",
                    ['[', ']'],
                    &binds,
                    matrix,
                );
                layer.list(
                    inner,
                    "uniform matrix4d[] restTransforms",
                    ['[', ']'],
                    &rests,
                    matrix,
                );
                Ok(())
            })?;
        }
        Ok(())
    }

    /// The joints and weights of the primitive `reader` reads, of `point_count` points, as the
    /// `primvars:skel:` primvars of its `Mesh` at `depth`, bound to the skeleton at
    /// `skeleton_path`. A primitive with no joints writes nothing.
    pub(super) fn write_skin_binding<'a, 's, F>(
        &mut self,
        reader: &gltf::mesh::Reader<'a, 's, F>,
        skeleton_path: &str,
        point_count: usize,
        depth: usize,
    ) -> Result<(), String>
    where
        F: Clone + Fn(gltf::Buffer<'a>) -> Option<&'s [u8]>,
    {
        let (Some(joints), Some(weights)) = (reader.read_joints(0), reader.read_weights(0)) else {
            return Ok(());
        };
        let joints: Vec<[u16; 4]> = joints.into_u16().collect();
        let weights: Vec<[f32; 4]> = weights.into_f32().collect();
        if joints.len() != point_count || weights.len() != point_count {
            return Err(format!(
                "a skinned primitive has {} joints and {} weights for its {point_count} points",
                joints.len(),
                weights.len()
            ));
        }
        self.line(depth, format_args!("rel skel:skeleton = <{skeleton_path}>"));
        self.list_of_elements(
            depth,
            "int[] primvars:skel:jointIndices",
            joints.iter().flatten(),
            |text, joint| {
                let _ = write!(text, "{joint}");
            },
        );
        self.list_of_elements(
            depth,
            "float[] primvars:skel:jointWeights",
            weights.iter().flatten(),
            |text, weight| {
                let _ = write!(text, "{weight}");
            },
        );
        Ok(())
    }

    /// A per-point primvar of `INFLUENCES_PER_POINT` values a point, as `list` writes it.
    fn list_of_elements<T>(
        &mut self,
        depth: usize,
        declaration: &str,
        items: impl IntoIterator<Item = T>,
        item: impl FnMut(&mut String, T),
    ) {
        self.list(depth, declaration, ['[', ']'], items, item);
        // `list` ends its line; the metadata goes in parentheses after the value.
        self.text.pop();
        let _ = writeln!(
            self.text,
            " (\n{indent}elementSize = {INFLUENCES_PER_POINT}\n{indent}interpolation = \"vertex\"\n{})",
            super::Indent(depth),
            indent = super::Indent(depth + 1),
        );
    }
}

fn matrix(text: &mut String, matrix: &Mat4d) {
    let rows: [[f64; 4]; 4] = (*matrix).into();
    text.push_str("( ");
    for (index, [a, b, c, d]) in rows.iter().enumerate() {
        if index > 0 {
            text.push_str(", ");
        }
        let _ = write!(text, "({a}, {b}, {c}, {d})");
    }
    text.push_str(" )");
}
