// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! `cargo xtask render-score-clip-camera` — the moving clip's camera path as a USD layer.
//!
//! The layer overrides the reference camera's `xformOp:translate` and `xformOp:rotateXYZ` with
//! one time sample per clip frame, at time code = frame. Given to the Scene node as an override,
//! with Scene Render playing the camera's time samples, the live set draws the same path the
//! Blender references were rendered along, one frame per time code, so a capture of it can be
//! graded with `render-score --clip`.

use std::fmt::Write as _;
use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::Args;

use super::reference_set::{CameraPose, MovingClipPlan, ReferenceSetManifest};

#[derive(Args)]
pub struct RenderScoreClipCameraArguments {
    /// The `.usda` layer to write.
    #[arg(long)]
    out: PathBuf,
    /// The reference-set manifest. Defaults to the repository's.
    #[arg(long)]
    manifest: Option<PathBuf>,
}

pub fn run(arguments: RenderScoreClipCameraArguments) -> Result<()> {
    let manifest_path = match arguments.manifest {
        Some(path) => path,
        None => crate::workspace_root()?.join(super::DEFAULT_MANIFEST),
    };
    let manifest = ReferenceSetManifest::read(&manifest_path)?;
    let clip = manifest
        .clip
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("the manifest plans no moving clip"))?;
    let camera = manifest
        .camera
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("the manifest names no camera"))?;
    let layer = clip_camera_layer(clip, &camera.prim)?;
    std::fs::write(&arguments.out, layer)
        .with_context(|| format!("writing {}", arguments.out.display()))?;
    println!(
        "{}: {} frames of {} at {} fps",
        arguments.out.display(),
        clip.frame_count(),
        camera.prim,
        clip.frames_per_second
    );
    Ok(())
}

/// The layer that moves `camera_prim` along `clip`, one time sample per frame.
pub fn clip_camera_layer(clip: &MovingClipPlan, camera_prim: &str) -> Result<String> {
    anyhow::ensure!(
        clip.frames_per_second > 0 && clip.seconds > 0,
        "the clip lasts {} seconds at {} frames per second, so it has no path to sample",
        clip.seconds,
        clip.frames_per_second
    );
    let prim_names: Vec<&str> = camera_prim
        .strip_prefix('/')
        .map(|path| path.split('/').collect())
        .unwrap_or_default();
    anyhow::ensure!(
        !prim_names.is_empty() && prim_names.iter().all(|name| is_a_prim_name(name)),
        "{camera_prim:?} is not an absolute prim path"
    );
    let poses: Vec<CameraPose> = (0..clip.frame_count())
        .map(|frame| clip.pose_at(frame))
        .collect();
    let samples = |part: fn(&CameraPose) -> [f64; 3], indent: &str| {
        poses
            .iter()
            .enumerate()
            .map(|(frame, pose)| {
                let [x, y, z] = part(pose);
                format!("{indent}{frame}: ({x}, {y}, {z}),\n")
            })
            .collect::<String>()
    };

    let mut layer = format!(
        "#usda 1.0\n(\n    doc = \"The render benchmark's moving clip: {camera_prim} along the \
         reference set's camera path, one time sample per frame. Written by `cargo xtask \
         render-score-clip-camera`.\"\n    startTimeCode = 0\n    endTimeCode = {}\n)\n\n",
        clip.frame_count() - 1
    );
    // The layer names no `timeCodesPerSecond`: a sublayer whose rate differs from the scene's
    // has its time codes rescaled to the scene's, and frame `f` must stay time code `f`.
    for (depth, name) in prim_names.iter().enumerate() {
        let indent = "    ".repeat(depth);
        writeln!(layer, "{indent}over \"{name}\"\n{indent}{{")?;
    }
    let indent = "    ".repeat(prim_names.len());
    let sample_indent = "    ".repeat(prim_names.len() + 1);
    write!(
        layer,
        "{indent}double3 xformOp:translate.timeSamples = {{\n{}{indent}}}\n\
         {indent}float3 xformOp:rotateXYZ.timeSamples = {{\n{}{indent}}}\n",
        samples(|pose| pose.translate, &sample_indent),
        samples(|pose| pose.rotate_xyz_degrees, &sample_indent),
    )?;
    for depth in (0..prim_names.len()).rev() {
        writeln!(layer, "{}}}", "    ".repeat(depth))?;
    }
    Ok(layer)
}

fn is_a_prim_name(name: &str) -> bool {
    let mut characters = name.chars();
    characters
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && characters.all(|character| character.is_ascii_alphanumeric() || character == '_')
}

#[cfg(test)]
mod tests;
