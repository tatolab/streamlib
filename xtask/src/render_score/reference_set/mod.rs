// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One scene's reference pictures, as its manifest lists them (the virtual set's is
//! `scripts/render_virtual_set_reference.json`), and the local copy of each one the scorer reads.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};

/// The manifest's kind for a Cycles picture: the ceiling a capture of a scene is graded against.
pub const CYCLES_KIND: &str = "cycles";

/// The manifest's kind for an EEVEE picture: the real-time bar.
pub const EEVEE_KIND: &str = "eevee";

/// The manifest's kind for camera footage through the ACES reference transforms: the ceiling a
/// capture of footage is graded against, as Cycles is for a scene.
pub const ACES_REFERENCE_KIND: &str = "aces";

/// What a picture's `url` starts with when it is published nowhere, as footage whose licence
/// keeps it off the internet: the rest says how to make it into the reference cache.
pub const UNPUBLISHED_PICTURE_URL_PREFIX: &str = "unpublished:";

/// The manifest's kind for a shot's presenter mask: white where the presenter's card shows. A
/// scene with no presenter has none, and every pixel of it is graded.
pub const PRESENTER_MASK_KIND: &str = "mask";

/// The manifest's shot name for the frames of the moving-camera clip.
pub const MOVING_CLIP_SHOT: &str = "clip";

/// The part of the manifest the scorer reads: the camera, its shots by name, the moving clip,
/// every picture, and the engines left out with why.
#[derive(Debug, Deserialize)]
pub struct ReferenceSetManifest {
    /// The camera every reference was rendered through; footage has none.
    #[serde(default)]
    pub camera: Option<ReferenceCamera>,
    pub shots: serde_json::Map<String, serde_json::Value>,
    pub clip: Option<MovingClipPlan>,
    pub pictures: Vec<ReferencePicture>,
    /// Each engine that could not render the scene, by its kind, with the reason: ALab is too big
    /// for EEVEE on the rig.
    #[serde(default)]
    pub not_rendered: BTreeMap<String, String>,
}

/// The camera every reference was rendered through.
#[derive(Debug, Deserialize)]
pub struct ReferenceCamera {
    /// The camera's prim path in the scene, `/Set/Shot`.
    pub prim: String,
}

/// The moving-camera clip: its timing and the path its camera follows.
#[derive(Debug, Deserialize)]
pub struct MovingClipPlan {
    pub frames_per_second: u32,
    pub seconds: u32,
    pub start: CameraPose,
    pub end: CameraPose,
}

/// A camera pose as the scene's xformOps hold it: a translate, then a rotateXYZ in degrees.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct CameraPose {
    pub translate: [f64; 3],
    #[serde(rename = "rotateXYZ")]
    pub rotate_xyz_degrees: [f64; 3],
}

impl MovingClipPlan {
    /// How many frames the clip has: one per frame of its seconds, and the last at its end pose.
    pub fn frame_count(&self) -> u32 {
        self.frames_per_second * self.seconds + 1
    }

    /// The camera's pose at `frame`, as the reference script places it: `start + (end - start)
    /// * t * t * (3 - 2 * t)` with `t = frame / (frames_per_second * seconds)`.
    pub fn pose_at(&self, frame: u32) -> CameraPose {
        let t = f64::from(frame) / f64::from(self.frames_per_second * self.seconds);
        let eased = t * t * (3.0 - 2.0 * t);
        let between = |start: [f64; 3], end: [f64; 3]| {
            std::array::from_fn(|axis| start[axis] + (end[axis] - start[axis]) * eased)
        };
        CameraPose {
            translate: between(self.start.translate, self.end.translate),
            rotate_xyz_degrees: between(self.start.rotate_xyz_degrees, self.end.rotate_xyz_degrees),
        }
    }
}

/// One rendered picture, where it is published and the SHA-256 it must have.
#[derive(Debug, Clone, Deserialize)]
pub struct ReferencePicture {
    pub file: String,
    pub kind: String,
    pub shot: String,
    pub width: u32,
    pub height: u32,
    pub sha256: String,
    pub url: String,
    /// The frame's index in the moving-camera clip; absent on a still.
    #[serde(default)]
    pub frame: Option<u32>,
}

impl ReferenceSetManifest {
    pub fn read(manifest_path: &Path) -> Result<Self> {
        let manifest_text = std::fs::read_to_string(manifest_path)
            .with_context(|| format!("reading {}", manifest_path.display()))?;
        serde_json::from_str(&manifest_text).with_context(|| {
            format!(
                "{} is not a reference-set manifest",
                manifest_path.display()
            )
        })
    }

    /// The kind of picture a still is graded against first: the ACES reference for footage,
    /// Cycles for a scene.
    pub fn ceiling_kind(&self) -> &'static str {
        if self
            .pictures
            .iter()
            .any(|picture| picture.kind == ACES_REFERENCE_KIND)
        {
            ACES_REFERENCE_KIND
        } else {
            CYCLES_KIND
        }
    }

    /// The still shots, in the manifest's order.
    pub fn still_shot_names(&self) -> impl Iterator<Item = &str> {
        self.shots.keys().map(String::as_str)
    }

    /// The still of `kind` for `shot` at `width × height`, refusing a shot the manifest
    /// rendered no such picture for.
    pub fn still(
        &self,
        kind: &str,
        shot: &str,
        width: u32,
        height: u32,
    ) -> Result<&ReferencePicture> {
        self.find_still(kind, shot, width, height).with_context(|| {
            format!("the manifest has no {kind} picture of the {shot} shot at {width}x{height}")
        })
    }

    /// The still of `kind` for `shot` at `width × height`, if the manifest rendered one: a
    /// scene with no presenter has no mask.
    pub fn find_still(
        &self,
        kind: &str,
        shot: &str,
        width: u32,
        height: u32,
    ) -> Option<&ReferencePicture> {
        self.pictures.iter().find(|picture| {
            picture.kind == kind
                && picture.shot == shot
                && picture.frame.is_none()
                && (picture.width, picture.height) == (width, height)
        })
    }

    /// The moving-camera clip's frames of `kind` at `width × height`, in frame order.
    pub fn moving_clip_frames(
        &self,
        kind: &str,
        width: u32,
        height: u32,
    ) -> Vec<&ReferencePicture> {
        let mut frames: Vec<&ReferencePicture> = self
            .pictures
            .iter()
            .filter(|picture| {
                picture.kind == kind
                    && picture.shot == MOVING_CLIP_SHOT
                    && picture.frame.is_some()
                    && (picture.width, picture.height) == (width, height)
            })
            .collect();
        frames.sort_by_key(|picture| picture.frame);
        frames
    }
}

impl ReferencePicture {
    /// The local copy of this picture under `cache_directory`, downloaded when it is missing or
    /// its bytes do not hash to the manifest's SHA-256.
    pub fn local_copy_in(&self, cache_directory: &Path) -> Result<PathBuf> {
        let local_path = cache_directory.join(&self.file);
        if local_path.is_file() && self.is_the_picture_at(&local_path)? {
            return Ok(local_path);
        }
        if let Some(how_to_make_it) = self.url.strip_prefix(UNPUBLISHED_PICTURE_URL_PREFIX) {
            anyhow::bail!(
                "{} is published nowhere and is not in {} with the manifest's SHA-256: {}",
                self.file,
                cache_directory.display(),
                how_to_make_it.trim()
            );
        }
        std::fs::create_dir_all(cache_directory)
            .with_context(|| format!("creating {}", cache_directory.display()))?;
        let partial_path = cache_directory.join(format!("{}.partial", self.file));
        let status = std::process::Command::new("curl")
            .args([
                "--fail",
                "--silent",
                "--show-error",
                "--location",
                "--retry",
                "3",
                "--output",
            ])
            .arg(&partial_path)
            .arg(&self.url)
            .status()
            .context("running curl")?;
        anyhow::ensure!(
            status.success(),
            "curl could not download {} ({status})",
            self.url
        );
        anyhow::ensure!(
            self.is_the_picture_at(&partial_path)?,
            "{} does not hash to the manifest's SHA-256 {}",
            self.url,
            self.sha256
        );
        std::fs::rename(&partial_path, &local_path)
            .with_context(|| format!("moving the download to {}", local_path.display()))?;
        Ok(local_path)
    }

    fn is_the_picture_at(&self, path: &Path) -> Result<bool> {
        let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        Ok(sha256_hex(&bytes).eq_ignore_ascii_case(&self.sha256))
    }
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests;
