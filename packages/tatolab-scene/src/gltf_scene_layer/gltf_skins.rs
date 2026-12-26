// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A glTF file's skins as UsdSkel skeletons: each skin a `Skeleton` prim under the scene's root
//! whose joints are its joint nodes, named by their paths below the root, with the bind
//! transform its inverse bind matrices give each and the rest transform its node hierarchy
//! gives each, animated by a `SkelAnimation` under it where the file's animation moves one; and each skinned primitive's joints and weights as the `primvars:skel:`
//! primvars of its `Mesh`, bound to its skin's skeleton.
//!
//! USD multiplies a row vector on the left, and writes a matrix row by row: glTF's column-major
//! matrices are USD's, column for row.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use openusd::gf::Mat4d;

use super::gltf_animations::{Parts, matrix_of, parts_of, quaternion, triple};
use super::{GLTF_SCENE_ROOT_PRIM, UsdaLayer, unique_prim_name};

/// The name of the prim under a skeleton that holds its animation.
const SKELETON_ANIMATION: &str = "Animation";

/// How many joints a glTF primitive's one set of `JOINTS_0` and `WEIGHTS_0` names each point.
const GLTF_JOINTS_PER_SET: usize = 4;

/// glTF's column-major matrix as USD's.
fn usd_matrix(columns: [[f32; 4]; 4]) -> Mat4d {
    Mat4d::from(columns.map(|column| column.map(f64::from)))
}

/// Where each skin's skeleton is written, and what the node hierarchy is: each node's parent
/// and the transform it composes to below the root.
#[derive(Default)]
pub(super) struct Skins {
    /// The name of each skin's `Skeleton` prim under the root, by the skin's index.
    skeleton_names: Vec<String>,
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
        let skeleton_names = document
            .skins()
            .map(|skin| unique_prim_name(skin.name(), "Skeleton", skin.index(), root_names))
            .collect();
        let mut skins = Self {
            skeleton_names,
            ..Self::default()
        };
        if skins.skeleton_names.is_empty() {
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
    pub(super) fn skeleton_path(&self, skin: &gltf::Skin) -> Option<String> {
        self.skeleton_names
            .get(skin.index())
            .map(|name| format!("/{GLTF_SCENE_ROOT_PRIM}/{name}"))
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
        let nodes: Vec<gltf::Node> = document.nodes().collect();
        let root = format!("/{GLTF_SCENE_ROOT_PRIM}/");
        for skin in document.skins() {
            let Some(name) = skins.skeleton_names.get(skin.index()) else {
                continue;
            };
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
            let parent_joints: Vec<Option<usize>> = joints
                .iter()
                .map(|&joint| {
                    std::iter::successors(skins.parents.get(&joint), |node| skins.parents.get(node))
                        .find(|node| joints.contains(node))
                        .copied()
                })
                .collect();
            let rests: Vec<Mat4d> = joints
                .iter()
                .zip(&parent_joints)
                .map(|(&joint, parent_joint)| match parent_joint {
                    Some(parent) => world_of(joint) * world_of(*parent).inverse_or_max(),
                    None => world_of(joint),
                })
                .collect();
            // The nodes each joint's transform composes through, itself first, up to its parent
            // joint.
            let chains: Vec<Vec<usize>> = joints
                .iter()
                .zip(&parent_joints)
                .map(|(&joint, parent_joint)| {
                    std::iter::successors(Some(joint), |node| skins.parents.get(node).copied())
                        .take_while(|node| Some(*node) != *parent_joint)
                        .collect()
                })
                .collect();
            self.prim("Skeleton", name, depth, |layer| {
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
                let path = format!("{root}{name}");
                layer.write_skeleton_animation(&path, &joint_names, &chains, &nodes, inner)
            })?;
        }
        Ok(())
    }

    /// The file's animation of the skeleton at `skeleton_path` as a `SkelAnimation` prim under it
    /// at `depth`, each of its `joint_names` composing through its chain of `chains`; nothing
    /// where it moves none of them.
    fn write_skeleton_animation(
        &mut self,
        skeleton_path: &str,
        joint_names: &[String],
        chains: &[Vec<usize>],
        nodes: &[gltf::Node],
        depth: usize,
    ) -> Result<(), String> {
        let animation = std::mem::take(&mut self.animation);
        let seconds = animation.times_placing(chains.iter().flatten().copied());
        if !seconds.is_empty() {
            let posed_at = |chain: &[usize], at: f64| -> Parts {
                let mut placed = chain.iter().filter_map(|&node| nodes.get(node));
                match (placed.next(), chain.len()) {
                    (Some(joint), 1) => animation.parts_at(joint, at),
                    (Some(joint), _) => parts_of(
                        placed.fold(matrix_of(animation.parts_at(joint, at)), |matrix, node| {
                            matrix * matrix_of(animation.parts_at(node, at))
                        }),
                    ),
                    (None, _) => parts_of(Mat4d::IDENTITY),
                }
            };
            let poses: Vec<Vec<Parts>> = seconds
                .iter()
                .map(|&at| chains.iter().map(|chain| posed_at(chain, at)).collect())
                .collect();
            self.line(
                depth,
                format_args!("rel skel:animationSource = <{skeleton_path}/{SKELETON_ANIMATION}>"),
            );
            self.prim("SkelAnimation", SKELETON_ANIMATION, depth, |layer| {
                let inner = depth + 1;
                layer.list(
                    inner,
                    "uniform token[] joints",
                    ['[', ']'],
                    joint_names,
                    |text, joint| {
                        let _ = write!(text, "\"{joint}\"");
                    },
                );
                let mut each_pose = |declaration: &str, part: &dyn Fn(&mut String, &Parts)| {
                    let mut frames = poses.iter();
                    layer.time_samples(inner, declaration, &seconds, |text, _| {
                        text.push('[');
                        for (index, pose) in frames.next().into_iter().flatten().enumerate() {
                            if index > 0 {
                                text.push_str(", ");
                            }
                            part(text, pose);
                        }
                        text.push(']');
                    });
                };
                each_pose("float3[] translations", &|text, pose| triple(text, pose.0));
                each_pose("quatf[] rotations", &|text, pose| quaternion(text, pose.1));
                // UsdSkel's `half3[]` would round a scale to a part in a thousand.
                each_pose("float3[] scales", &|text, pose| triple(text, pose.2));
                Ok(())
            })?;
        }
        self.animation = animation;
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
        self.list_with_interpolation(
            depth,
            "int[] primvars:skel:jointIndices",
            Some(GLTF_JOINTS_PER_SET),
            "vertex",
            joints.iter().flatten(),
            |text, joint| {
                let _ = write!(text, "{joint}");
            },
        );
        self.list_with_interpolation(
            depth,
            "float[] primvars:skel:jointWeights",
            Some(GLTF_JOINTS_PER_SET),
            "vertex",
            weights.iter().flatten(),
            |text, weight| {
                let _ = write!(text, "{weight}");
            },
        );
        Ok(())
    }
}

fn matrix(text: &mut String, matrix: &Mat4d) {
    crate::scene_stage_layers::write_matrix4d(text, &(*matrix).into());
}
