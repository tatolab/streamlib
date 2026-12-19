// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The reference suite: every scene `render-score --suite` grades, as
//! `scripts/render_reference_suite.json` lists them, each with its credit, its shots and the
//! manifest of its Blender references.
//!
//! The virtual set is in the tree. Every other scene is fetched by name on demand with
//! `cargo xtask render-score-fetch-scene`, into `target/reference-scenes/<name>/`, and wrapped
//! there in a layer that frames it the way the virtual set is framed: a stage Y up in meters
//! whose default prim `/Set` holds the scene, a dome light and the camera `/Set/Shot`. The
//! reference script and Scene Render both open that wrapper.
//!
//! `--captures` holds one directory per scene, named as the suite names it:
//!
//! - `<shot>.png` for each of its shots, as one scene's grading takes them;
//! - `frame_times.json` and `node_timings.json`, the run's, when it ran, and `beat.txt`, the beat
//!   its project was on, written `<frames>/<per_seconds>`, when it is not the one `--beat` names;
//! - `refused.txt` instead, holding the reason, when Scene Render could not open the scene.
//!
//! A scene with neither is reported as not captured. No scene is left out of the report: the
//! suite shows where the renderer falls short, and every row says why.

pub mod fetch_scene;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use streamlib_runtime_client_contract::local_api_wire_contract::ProjectBeat;

use super::moving_clip::{FrameTimeSpread, parse_a_beat};
use super::reference_set::CYCLES_KIND;
use super::{RenderScoreReport, SceneToGrade, grade_a_scene};

/// The suite, from the repository root.
pub const DEFAULT_SUITE_MANIFEST: &str = "scripts/render_reference_suite.json";

/// Where fetched scenes are kept, one directory per scene, from the repository root.
pub const FETCHED_SCENES: &str = "target/reference-scenes";

/// The suite manifest.
#[derive(Debug, Deserialize)]
pub struct ReferenceSuite {
    pub scenes: Vec<SuiteScene>,
}

/// One scene of the suite.
#[derive(Debug, Deserialize)]
pub struct SuiteScene {
    /// The name it is fetched, captured and reported by.
    pub name: String,
    /// What kind of scene it is: an interior, a street, a product shot.
    pub kind: String,
    pub credit: SceneCredit,
    /// The scene's USD in the tree, from the repository root, for a scene that is not fetched.
    #[serde(default)]
    pub scene: Option<String>,
    /// The archives a fetch downloads and unpacks, in order: a later one may overwrite files of
    /// an earlier one.
    #[serde(default)]
    pub fetch: Vec<fetch_scene::FetchedArchive>,
    /// How a fetched scene is wrapped to be framed and lit.
    #[serde(default)]
    pub wrap: Option<fetch_scene::SceneWrap>,
    /// The shots its references are rendered from, the first being where the wrapper puts the
    /// camera. Empty for the virtual set, whose shots its reference script holds.
    #[serde(default)]
    pub shots: Vec<SuiteShot>,
    /// Its reference manifest, from the repository root.
    pub references: String,
}

/// Who made a scene, where it comes from and under what license.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SceneCredit {
    pub title: String,
    /// The copyright notice the license asks publications of the scene and pictures of it to
    /// carry.
    pub notice: String,
    pub source: String,
    pub license: String,
    #[serde(default)]
    pub license_url: Option<String>,
}

/// One camera pose a scene is rendered from, in the wrapper's frame: Y up, meters.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct SuiteShot {
    pub name: String,
    pub translate: [f64; 3],
    #[serde(rename = "rotateXYZ")]
    pub rotate_xyz_degrees: [f64; 3],
    /// The lens for this shot, in millimeters, where it differs from the wrapper camera's.
    #[serde(default, rename = "focalLength")]
    pub focal_length_mm: Option<f64>,
}

impl ReferenceSuite {
    pub fn read(suite_path: &Path) -> Result<Self> {
        let suite_text = std::fs::read_to_string(suite_path)
            .with_context(|| format!("reading {}", suite_path.display()))?;
        serde_json::from_str(&suite_text)
            .with_context(|| format!("{} is not a reference-suite manifest", suite_path.display()))
    }

    /// The scene named `name`.
    pub fn scene(&self, name: &str) -> Result<&SuiteScene> {
        self.scenes
            .iter()
            .find(|scene| scene.name == name)
            .with_context(|| {
                let names: Vec<&str> = self
                    .scenes
                    .iter()
                    .map(|scene| scene.name.as_str())
                    .collect();
                format!("the suite has no scene {name:?}; it has {names:?}")
            })
    }
}

/// How one scene of the suite came out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SceneOutcome {
    /// Its captures were graded.
    Graded,
    /// Scene Render could not open it.
    Refused,
    /// No capture of it was taken.
    NotCaptured,
    /// Its captures could not be graded.
    NotGraded,
}

/// One scene's row of the suite report.
#[derive(Debug, Clone, Serialize)]
pub struct SuiteRow {
    pub scene: String,
    pub kind: String,
    pub credit: SceneCredit,
    pub outcome: SceneOutcome,
    /// Why it was not graded, or what holds it short of a frame on each tick of its run's beat.
    pub reason: Option<String>,
    pub stills_graded: usize,
    /// The mean over its shots, against Cycles.
    pub flip_against_cycles: Option<f64>,
    pub ssim_against_cycles: Option<f64>,
    pub lpips_against_cycles: Option<f64>,
    pub frame_times: Option<FrameTimeSpread>,
    /// Whether its frames reach the screen once on each tick of the beat its run was on.
    pub holds_its_beat: Option<bool>,
}

/// Grade every scene of the suite at `suite_path`, write `suite.json` into `out` beside each
/// scene's own directory of grades, and print a row per scene.
pub fn grade_the_suite(
    repository_root: &Path,
    suite_path: &Path,
    captures: &Path,
    out: &Path,
    reference_cache: &Path,
    without_learned_metrics: bool,
    beat_unless_a_capture_names_its_own: ProjectBeat,
) -> Result<Vec<SuiteRow>> {
    let suite = ReferenceSuite::read(suite_path)?;
    std::fs::create_dir_all(out).with_context(|| format!("creating {}", out.display()))?;
    let mut rows = Vec::new();
    for scene in &suite.scenes {
        let scene_captures = captures.join(&scene.name);
        let refusal_path = scene_captures.join("refused.txt");
        let row = if refusal_path.is_file() {
            let reason = std::fs::read_to_string(&refusal_path)
                .with_context(|| format!("reading {}", refusal_path.display()))?;
            SuiteRow::without_grades(scene, SceneOutcome::Refused, reason.trim())
        } else if !scene_captures.is_dir() {
            SuiteRow::without_grades(
                scene,
                SceneOutcome::NotCaptured,
                &format!("{} holds no capture", scene_captures.display()),
            )
        } else {
            println!("— {} —", scene.name);
            let present = |name: &str| Some(scene_captures.join(name)).filter(|path| path.exists());
            let (clip, frame_times, node_timings) = (
                present("clip"),
                present("frame_times.json"),
                present("node_timings.json"),
            );
            let beat = match present("beat.txt") {
                Some(path) => std::fs::read_to_string(&path)
                    .with_context(|| format!("reading {}", path.display()))
                    .and_then(|written| {
                        parse_a_beat(&written)
                            .with_context(|| format!("reading the beat in {}", path.display()))
                    }),
                None => Ok(beat_unless_a_capture_names_its_own),
            };
            let graded = beat.and_then(|beat| {
                grade_a_scene(
                    repository_root,
                    &SceneToGrade {
                        manifest: &repository_root.join(&scene.references),
                        captures: &scene_captures,
                        out: &out.join(&scene.name),
                        clip: clip.as_deref(),
                        frame_times: frame_times.as_deref(),
                        beat,
                        node_timings: node_timings.as_deref(),
                        reference_cache: &reference_cache.join(&scene.name),
                        without_learned_metrics,
                    },
                )
            });
            match graded {
                Ok(report) => SuiteRow::graded(scene, &report),
                Err(failure) => SuiteRow::without_grades(
                    scene,
                    SceneOutcome::NotGraded,
                    &format!("{failure:#}"),
                ),
            }
        };
        rows.push(row);
    }
    let suite_report_path = out.join("suite.json");
    std::fs::write(&suite_report_path, serde_json::to_vec_pretty(&rows)?)
        .with_context(|| format!("writing {}", suite_report_path.display()))?;
    print!("{}", suite_summary(&rows));
    println!("suite: {}", suite_report_path.display());
    Ok(rows)
}

impl SuiteRow {
    fn without_grades(scene: &SuiteScene, outcome: SceneOutcome, reason: &str) -> Self {
        Self {
            scene: scene.name.clone(),
            kind: scene.kind.clone(),
            credit: scene.credit.clone(),
            outcome,
            reason: Some(reason.to_owned()),
            stills_graded: 0,
            flip_against_cycles: None,
            ssim_against_cycles: None,
            lpips_against_cycles: None,
            frame_times: None,
            holds_its_beat: None,
        }
    }

    /// The row of a scene graded into `report`: its means against Cycles, and whether its
    /// frames reach the screen once on each tick of the beat its run was on.
    pub fn graded(scene: &SuiteScene, report: &RenderScoreReport) -> Self {
        let against_cycles: Vec<_> = report
            .stills
            .iter()
            .filter(|still| still.against == CYCLES_KIND)
            .collect();
        let mean = |values: Vec<f64>| {
            (!values.is_empty() && values.len() == against_cycles.len())
                .then(|| values.iter().sum::<f64>() / values.len() as f64)
        };
        let holds_its_beat = report.frame_times.map(|frame_times| {
            // A mean of frames that each take one tick is the tick, give or take the
            // nanosecond the tick the run ends on is rounded up to, spread over its frames, and
            // the rounding of the sum.
            const ONE_NANOSECOND_MS: f64 = 1e-6;
            let frame_count = frame_times.percentiles.frame_count.max(1) as f64;
            frame_times.mean_on_screen_frame_ms
                <= frame_times.beat_period_ms + ONE_NANOSECOND_MS / frame_count + 1e-9
        });
        Self {
            scene: scene.name.clone(),
            kind: scene.kind.clone(),
            credit: scene.credit.clone(),
            outcome: SceneOutcome::Graded,
            reason: match (holds_its_beat, report.frame_times) {
                (Some(false), Some(frame_times)) => Some(format!(
                    "below its beat of {:.1} fps: {:.1} fps on screen, a frame every {:.2} ms on \
                     average, over the {:.2} ms a tick allows (median frame {:.2} ms)",
                    1000.0 / frame_times.beat_period_ms,
                    frame_times.on_screen_fps(),
                    frame_times.mean_on_screen_frame_ms,
                    frame_times.beat_period_ms,
                    frame_times.percentiles.median_ms
                )),
                (None, _) => Some("no frame times were captured".to_owned()),
                _ => None,
            },
            stills_graded: report.stills.len(),
            flip_against_cycles: mean(against_cycles.iter().map(|still| still.flip).collect()),
            ssim_against_cycles: mean(against_cycles.iter().map(|still| still.ssim).collect()),
            lpips_against_cycles: mean(
                against_cycles
                    .iter()
                    .filter_map(|still| still.lpips)
                    .collect(),
            ),
            frame_times: report.frame_times,
            holds_its_beat,
        }
    }
}

/// The suite report as the lines a terminal shows: a row per scene.
pub fn suite_summary(rows: &[SuiteRow]) -> String {
    let number = |value: Option<f64>, digits: usize| {
        value.map_or_else(|| "-".to_owned(), |value| format!("{value:.digits$}"))
    };
    let mut summary = format!(
        "reference suite\n  {:<14} {:<20} {:<12} {:>8} {:>8} {:>8} {:>10}  reason\n",
        "scene", "kind", "outcome", "FLIP", "SSIM", "LPIPS", "median ms"
    );
    for row in rows {
        let outcome = match row.outcome {
            SceneOutcome::Graded => "graded",
            SceneOutcome::Refused => "refused",
            SceneOutcome::NotCaptured => "not captured",
            SceneOutcome::NotGraded => "not graded",
        };
        summary.push_str(&format!(
            "  {:<14} {:<20} {:<12} {:>8} {:>8} {:>8} {:>10}  {}\n",
            row.scene,
            row.kind,
            outcome,
            number(row.flip_against_cycles, 4),
            number(row.ssim_against_cycles, 4),
            number(row.lpips_against_cycles, 4),
            number(
                row.frame_times
                    .map(|frame_times| frame_times.percentiles.median_ms),
                2,
            ),
            row.reason.as_deref().unwrap_or("")
        ));
    }
    summary
}

/// Where the scene `name` is fetched to under the repository root.
pub fn fetched_scene_directory(repository_root: &Path, name: &str) -> PathBuf {
    repository_root.join(FETCHED_SCENES).join(name)
}

#[cfg(test)]
mod tests;
