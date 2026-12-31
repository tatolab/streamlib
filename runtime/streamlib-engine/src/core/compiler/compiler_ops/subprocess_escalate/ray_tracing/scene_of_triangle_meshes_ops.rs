// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Scenes a helper builds over the meshes of a geometry buffer it holds, and
//! places again as they move: neither waits for the GPU, so a node may ask for
//! either while a frame runs.

use super::super::graphics::geometry_buffer_the_helper_holds;
use super::super::handle_lifecycle::EscalateHandleRegistry;
use super::super::hex_encoded_wire_bytes::decode_hex;
use super::ray_tracing_kernel_ops::answer_a_structure_build;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateResponse;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestBuildSceneOfTriangleMeshes, EscalateRequestPlaceTheMeshesOfAScene,
};
use crate::core::context::GpuContextLimitedAccess;
use crate::core::error::{Error, Result};
use crate::vulkan::rhi::{CornersOfAScene, MeshPlacedInAScene, TriangleMeshOfAScene};

/// The four-byte words one placed mesh takes on the wire: its transform, its
/// mesh and its mask.
const WORDS_OF_A_PLACED_MESH: usize = 14;

pub(in super::super) fn handle_build_scene_of_triangle_meshes(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    rid: String,
    req: EscalateRequestBuildSceneOfTriangleMeshes,
) -> EscalateResponse {
    let built = build_scene_of_triangle_meshes(sandbox, registry, &req);
    answer_a_structure_build(rid, "build_scene_of_triangle_meshes", built)
}

fn build_scene_of_triangle_meshes(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    req: &EscalateRequestBuildSceneOfTriangleMeshes,
) -> Result<String> {
    let context = sandbox.host_inner();
    context
        .device()
        .inner
        .refuse_without_the_ray_tracing_tier("build_scene_of_triangle_meshes")?;
    let corners = geometry_buffer_the_helper_holds(registry, "the scene", &req.surface_id)?;
    let meshes: Vec<TriangleMeshOfAScene> = pairs_of("meshes_hex", "mesh", &req.meshes_hex)?
        .into_iter()
        .map(|[first_vertex, vertex_count]| TriangleMeshOfAScene {
            first_vertex,
            vertex_count,
        })
        .collect();
    let scene = context.build_scene_of_triangle_meshes(
        &req.label,
        &CornersOfAScene {
            buffer: &corners,
            stride: req.stride,
            position_offset: req.position_offset,
        },
        &meshes,
        &placed_meshes_of(&req.placed_hex)?,
    )?;
    let acceleration_structure_id = context.register_acceleration_structure(scene);
    registry.hold_acceleration_structure_built_for_the_helper(acceleration_structure_id.clone());
    Ok(acceleration_structure_id)
}

pub(in super::super) fn handle_place_the_meshes_of_a_scene(
    sandbox: &GpuContextLimitedAccess,
    rid: String,
    req: EscalateRequestPlaceTheMeshesOfAScene,
) -> EscalateResponse {
    let placed = (|| {
        let context = sandbox.host_inner();
        let scene = context
            .acceleration_structure_by_id(&req.acceleration_structure_id)
            .ok_or_else(|| {
                Error::GpuError(format!(
                    "no acceleration structure is registered under id {:?}",
                    req.acceleration_structure_id
                ))
            })?;
        let replaced_runs = req
            .replaced_runs_hex
            .as_deref()
            .map(|hex| pairs_of("replaced_runs_hex", "run", hex))
            .transpose()?;
        context.place_the_meshes_of_a_scene(
            &scene,
            &placed_meshes_of(&req.placed_hex)?,
            replaced_runs.as_deref(),
        )?;
        Ok(req.acceleration_structure_id.clone())
    })();
    answer_a_structure_build(rid, "place_the_meshes_of_a_scene", placed)
}

/// The little-endian u32s `hex` spells.
fn words_of(what: &str, hex: &str) -> Result<Vec<u32>> {
    let bytes = decode_hex(hex)
        .map_err(|e| Error::Configuration(format!("{what} does not decode: {e}")))?;
    let (words, rest) = bytes.as_chunks::<4>();
    if !rest.is_empty() {
        return Err(Error::Configuration(format!(
            "{what} holds {} byte(s), which is no whole number of 4-byte words",
            bytes.len()
        )));
    }
    Ok(words.iter().map(|word| u32::from_le_bytes(*word)).collect())
}

/// The pairs of little-endian u32s `hex` spells, one to each `each`.
fn pairs_of(what: &str, each: &str, hex: &str) -> Result<Vec<[u32; 2]>> {
    let words = words_of(what, hex)?;
    let (pairs, rest) = words.as_chunks::<2>();
    if !rest.is_empty() {
        return Err(Error::Configuration(format!(
            "{what} holds {} words, and a {each} is 2",
            words.len()
        )));
    }
    Ok(pairs.to_vec())
}

fn placed_meshes_of(hex: &str) -> Result<Vec<MeshPlacedInAScene>> {
    let words = words_of("placed_hex", hex)?;
    let (placed, rest) = words.as_chunks::<WORDS_OF_A_PLACED_MESH>();
    if !rest.is_empty() {
        return Err(Error::Configuration(format!(
            "placed_hex holds {} words, and a placed mesh is {WORDS_OF_A_PLACED_MESH}",
            words.len()
        )));
    }
    placed
        .iter()
        .enumerate()
        .map(|(place, words)| {
            let mask = u8::try_from(words[13]).map_err(|_| {
                Error::Configuration(format!(
                    "placing {place} has mask {:#x}, and a mask is 8 bits",
                    words[13]
                ))
            })?;
            Ok(MeshPlacedInAScene {
                transform: std::array::from_fn(|row| {
                    std::array::from_fn(|column| f32::from_bits(words[4 * row + column]))
                }),
                mesh: words[12],
                mask,
            })
        })
        .collect()
}
