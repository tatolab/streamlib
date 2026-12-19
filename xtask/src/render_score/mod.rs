// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! `cargo xtask render-score` — the render benchmark's scorer.
//!
//! With `--suite` it grades every scene of the reference suite, [`reference_suite`], and reports
//! a row per scene. Without, it grades one scene; by default the virtual set: captured frames
//! against the Blender references
//! `scripts/render_virtual_set_reference.json` lists: FLIP, SSIM and LPIPS for each still shot
//! against Cycles and against EEVEE with the presenter's card left out, or for camera footage
//! against its ACES reference, as `scripts/render_slog3_clip_reference.json` lists, and for a moving-camera
//! clip how much the picture flickers where it should hold still and ColorVideoVDP's JOD. It
//! writes the scores, the run's frame times and node timings into one `scores.json` a PR quotes
//! and a later run compares with, a FLIP error map per shot and reference, and a contact sheet.
//!
//! Frames reach this tool as PNGs decoded from an encoded track, as the codec proof's do. It is
//! its own command rather than a verb of `cargo xtask psnr`, which grades a codec round trip
//! against pass floors; the two share their PNG reading in [`crate::rgba8_image`].

pub mod clip_camera;
pub mod contact_sheet;
pub mod learned_metrics;
pub mod moving_clip;
pub mod picture_scores;
pub mod reference_set;
pub mod reference_suite;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use clap::Args;
use serde::{Deserialize, Serialize};
use streamlib_runtime_client_contract::local_api_wire_contract::ProjectBeat;

use self::contact_sheet::contact_sheet;
use self::learned_metrics::{
    LearnedMetricsClip, LearnedMetricsJob, LearnedMetricsResult, LearnedMetricsStill,
};
use self::moving_clip::{
    FrameTimeSpread, StillRegionChange, best_aligned_capture_start, luma_thumbnail,
};
use self::picture_scores::{PictureScores, ScoredPixels};
use self::reference_set::{
    EEVEE_KIND, PRESENTER_MASK_KIND, ReferencePicture, ReferenceSetManifest, sha256_hex,
};
use crate::rgba8_image::Rgba8Image;

/// The manifest, from the repository root.
const DEFAULT_MANIFEST: &str = "scripts/render_virtual_set_reference.json";

/// Where downloaded references are kept between runs, from the repository root.
const DEFAULT_REFERENCE_CACHE: &str = "target/render-score-references";

/// How much each clip frame shrinks before a longer capture is aligned with the reference clip:
/// 1280x720 becomes 80x45.
const CLIP_ALIGNMENT_SHRINK_FACTOR: u32 = 16;

/// How much the contact sheet shrinks each picture: 1280x720 becomes 640x360.
const CONTACT_SHEET_SHRINK_FACTOR: u32 = 2;

#[derive(Args)]
pub struct RenderScoreArguments {
    /// Directory holding one captured still per shot, named `<shot>.png` (`default.png`,
    /// `close.png`). Its extent picks the references' size.
    #[arg(long)]
    captures: PathBuf,
    /// Directory the scores, error maps and contact sheet are written to.
    #[arg(long)]
    out: PathBuf,
    /// Directory of the moving-camera clip's captured frames, scored in file-name order against
    /// the manifest's EEVEE clip frames. A capture with more frames than the clip, such as a
    /// live run playing it in a loop, is scored from the run of frames that best matches it.
    #[arg(long)]
    clip: Option<PathBuf>,
    /// JSON array of the run's frame times in milliseconds, one per frame, reported as their
    /// median, 99th percentile and worst, and as the frames a second they reach the screen at,
    /// which the suite grades against the beat the run was on.
    #[arg(long)]
    frame_times: Option<PathBuf>,
    /// The beat the captured run's project was on, written `<frames>/<per_seconds>` as its
    /// clock names it; its frame times are scored on its ticks. 60/1, a project's beat when its
    /// clock names none, when absent.
    #[arg(long, value_parser = moving_clip::parse_a_beat, default_value = "60/1")]
    beat: ProjectBeat,
    /// JSON array of the run's node timings, as `tatolab graph` shows a node's `metrics.timings`:
    /// `[{"name": "whole frame", "average_ms": 19.0}, ...]`.
    #[arg(long)]
    node_timings: Option<PathBuf>,
    /// The reference-set manifest, or with `--suite` the suite's. Defaults to the virtual set's,
    /// or the repository's suite.
    #[arg(long)]
    manifest: Option<PathBuf>,
    /// Where downloaded references are kept, in one directory per scene with `--suite`. Defaults
    /// to `target/render-score-references`.
    #[arg(long)]
    reference_cache: Option<PathBuf>,
    /// Leave out LPIPS and ColorVideoVDP, which run under `uv` with torch.
    #[arg(long)]
    without_learned_metrics: bool,
    /// Grade every scene of the reference suite instead of one: `--manifest` names the suite,
    /// defaulting to `scripts/render_reference_suite.json`, and `--captures` holds one
    /// directory per scene, as [`reference_suite`] lays out.
    #[arg(long, conflicts_with_all = ["clip", "frame_times", "node_timings"])]
    suite: bool,
}

/// Everything one run measured: the file a PR quotes.
#[derive(Debug, Serialize)]
pub struct RenderScoreReport {
    pub reference_set_manifest_sha256: String,
    pub width: u32,
    pub height: u32,
    pub stills: Vec<StillScore>,
    pub moving_clip: Option<MovingClipScore>,
    pub frame_times: Option<FrameTimeSpread>,
    pub node_timings: Vec<NodeTiming>,
}

/// One shot's capture against one reference.
#[derive(Debug, Serialize)]
pub struct StillScore {
    pub shot: String,
    pub against: String,
    pub flip: f64,
    pub ssim: f64,
    pub lpips: Option<f64>,
}

/// The moving-camera clip's scores against the EEVEE clip.
#[derive(Debug, Serialize)]
pub struct MovingClipScore {
    pub frame_count: usize,
    /// The index, in file-name order, of the capture frame the scored run starts at.
    pub capture_start_frame: usize,
    pub still_region_change: StillRegionChange,
    pub color_video_vdp_jod: Option<f64>,
}

/// One named timing a node reported, averaged over a second.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeTiming {
    pub name: String,
    pub average_ms: f64,
}

pub fn run(arguments: RenderScoreArguments) -> Result<()> {
    let repository_root = crate::workspace_root()?;
    let reference_cache = arguments
        .reference_cache
        .clone()
        .unwrap_or_else(|| repository_root.join(DEFAULT_REFERENCE_CACHE));
    if arguments.suite {
        let suite_path = arguments
            .manifest
            .clone()
            .unwrap_or_else(|| repository_root.join(reference_suite::DEFAULT_SUITE_MANIFEST));
        return reference_suite::grade_the_suite(
            &repository_root,
            &suite_path,
            &arguments.captures,
            &arguments.out,
            &reference_cache,
            arguments.without_learned_metrics,
            arguments.beat,
        )
        .map(|_| ());
    }
    let manifest_path = arguments
        .manifest
        .clone()
        .unwrap_or_else(|| repository_root.join(DEFAULT_MANIFEST));
    grade_a_scene(
        &repository_root,
        &SceneToGrade {
            manifest: &manifest_path,
            captures: &arguments.captures,
            out: &arguments.out,
            clip: arguments.clip.as_deref(),
            frame_times: arguments.frame_times.as_deref(),
            beat: arguments.beat,
            node_timings: arguments.node_timings.as_deref(),
            reference_cache: &reference_cache,
            without_learned_metrics: arguments.without_learned_metrics,
        },
    )
    .map(|_| ())
}

/// Where one scene's references, captures and run measurements are, and where its grades go.
pub(crate) struct SceneToGrade<'a> {
    pub(crate) manifest: &'a Path,
    pub(crate) captures: &'a Path,
    pub(crate) out: &'a Path,
    pub(crate) clip: Option<&'a Path>,
    pub(crate) frame_times: Option<&'a Path>,
    /// The beat the run whose frame times these are was on.
    pub(crate) beat: ProjectBeat,
    pub(crate) node_timings: Option<&'a Path>,
    pub(crate) reference_cache: &'a Path,
    pub(crate) without_learned_metrics: bool,
}

/// Grade one scene's captures against its references, write its `scores.json`, error maps and
/// contact sheet into its `out`, and print its summary.
pub(crate) fn grade_a_scene(
    repository_root: &Path,
    scene: &SceneToGrade<'_>,
) -> Result<RenderScoreReport> {
    let manifest = ReferenceSetManifest::read(scene.manifest)?;
    std::fs::create_dir_all(scene.out)
        .with_context(|| format!("creating {}", scene.out.display()))?;

    let graded = grade_the_stills(&manifest, scene.captures, scene.reference_cache, scene.out)?;
    let moving_clip = scene
        .clip
        .map(|clip_directory| {
            grade_the_moving_clip(
                &manifest,
                clip_directory,
                graded.extent,
                scene.reference_cache,
            )
        })
        .transpose()?;

    let learned = if scene.without_learned_metrics {
        None
    } else {
        Some(
            LearnedMetricsJob {
                stills: graded.learned_metrics_stills,
                clip: moving_clip.as_ref().map(|clip| clip.learned_metrics_clip()),
            }
            .run(repository_root, scene.out)?,
        )
    };

    let report = RenderScoreReport {
        reference_set_manifest_sha256: sha256_hex(
            &std::fs::read(scene.manifest)
                .with_context(|| format!("reading {}", scene.manifest.display()))?,
        ),
        width: graded.extent.0,
        height: graded.extent.1,
        stills: with_lpips(graded.still_scores, learned.as_ref()),
        moving_clip: moving_clip.map(|clip| MovingClipScore {
            frame_count: clip.capture_frame_paths.len(),
            capture_start_frame: clip.capture_start_frame,
            still_region_change: clip.still_region_change,
            color_video_vdp_jod: learned
                .as_ref()
                .and_then(|learned| learned.clip.as_ref())
                .map(|clip| clip.color_video_vdp_jod),
        }),
        frame_times: scene
            .frame_times
            .map(|path| FrameTimeSpread::of(&read_json::<Vec<f64>>(path)?, scene.beat))
            .transpose()?,
        node_timings: scene
            .node_timings
            .map(read_json::<Vec<NodeTiming>>)
            .transpose()?
            .unwrap_or_default(),
    };

    let contact_sheet_path = scene.out.join("contact-sheet.png");
    let sheet_rows: Vec<Vec<&Rgba8Image>> = graded
        .contact_sheet_rows
        .iter()
        .map(|row| row.iter().collect())
        .collect();
    contact_sheet(&sheet_rows, CONTACT_SHEET_SHRINK_FACTOR)?.write_png(&contact_sheet_path)?;
    let scores_path = scene.out.join("scores.json");
    std::fs::write(&scores_path, serde_json::to_vec_pretty(&report)?)
        .with_context(|| format!("writing {}", scores_path.display()))?;

    print!("{}", report_summary(&report));
    println!("scores: {}", scores_path.display());
    println!(
        "contact sheet (Cycles or the ACES reference | EEVEE | capture | FLIP vs the first): {}",
        contact_sheet_path.display()
    );
    Ok(report)
}

/// What grading the stills produced.
struct GradedStills {
    extent: (u32, u32),
    still_scores: Vec<StillScore>,
    learned_metrics_stills: Vec<LearnedMetricsStill>,
    /// Per shot: the ceiling (Cycles, or the ACES reference for footage), EEVEE, the capture and the FLIP
    /// error map against the ceiling.
    contact_sheet_rows: Vec<[Rgba8Image; 4]>,
}

fn grade_the_stills(
    manifest: &ReferenceSetManifest,
    captures_directory: &Path,
    reference_cache: &Path,
    out_directory: &Path,
) -> Result<GradedStills> {
    let mut extent = None;
    let mut graded = GradedStills {
        extent: (0, 0),
        still_scores: Vec::new(),
        learned_metrics_stills: Vec::new(),
        contact_sheet_rows: Vec::new(),
    };
    for shot in manifest.still_shot_names() {
        let capture_path = captures_directory.join(format!("{shot}.png"));
        let capture = Rgba8Image::read_png(&capture_path)?;
        let (width, height) = *extent.get_or_insert((capture.pixel_width, capture.pixel_height));
        anyhow::ensure!(
            (capture.pixel_width, capture.pixel_height) == (width, height),
            "{} is {}x{}, but the other captures are {width}x{height}",
            capture_path.display(),
            capture.pixel_width,
            capture.pixel_height
        );
        let mask_path = manifest
            .find_still(PRESENTER_MASK_KIND, shot, width, height)
            .map(|mask| mask.local_copy_in(reference_cache))
            .transpose()?;
        let scored = match &mask_path {
            Some(mask_path) => {
                ScoredPixels::outside_the_presenter_mask(&Rgba8Image::read_png(mask_path)?)
            }
            None => ScoredPixels::every_pixel(width, height),
        };

        // The ceiling, Cycles or the ACES reference, then EEVEE, in the order the report and the sheet
        // show them.
        let ceiling_kind = manifest.ceiling_kind();
        let mut ceiling = None;
        let mut eevee = None;
        let mut flip_error_map_against_the_ceiling = None;
        for kind in [ceiling_kind, EEVEE_KIND] {
            if kind != ceiling_kind && manifest.not_rendered.contains_key(kind) {
                continue;
            }
            let reference_path = manifest
                .still(kind, shot, width, height)?
                .local_copy_in(reference_cache)?;
            let reference = Rgba8Image::read_png(&reference_path)?;
            let scores = PictureScores::of(&reference, &capture, &scored)?;
            scores
                .flip_error_map
                .write_png(&out_directory.join(format!("flip-{shot}-{kind}.png")))?;
            graded.still_scores.push(StillScore {
                shot: shot.to_owned(),
                against: kind.to_owned(),
                flip: scores.flip,
                ssim: scores.structural_similarity,
                lpips: None,
            });
            graded.learned_metrics_stills.push(LearnedMetricsStill {
                name: still_name(shot, kind),
                reference: reference_path,
                capture: capture_path.clone(),
                mask: mask_path.clone(),
            });
            if kind == ceiling_kind {
                flip_error_map_against_the_ceiling = Some(scores.flip_error_map);
                ceiling = Some(reference);
            } else {
                eevee = Some(reference);
            }
        }
        let not_graded =
            || anyhow::anyhow!("the {shot} shot was not graded against {ceiling_kind}");
        let ceiling = ceiling.ok_or_else(not_graded)?;
        let flip_error_map = flip_error_map_against_the_ceiling.ok_or_else(not_graded)?;
        // An engine the manifest left out shows as a black picture in its column.
        let eevee = match eevee {
            Some(eevee) => eevee,
            None => Rgba8Image::from_rgba_bytes(
                width,
                height,
                vec![0; width as usize * height as usize * 4],
            )?,
        };
        graded
            .contact_sheet_rows
            .push([ceiling, eevee, capture, flip_error_map]);
    }
    graded.extent = extent.ok_or_else(|| anyhow::anyhow!("the manifest lists no shot"))?;
    Ok(graded)
}

/// What grading the moving clip produced.
struct GradedMovingClip {
    reference_frame_paths: Vec<PathBuf>,
    capture_frame_paths: Vec<PathBuf>,
    capture_start_frame: usize,
    frames_per_second: u32,
    still_region_change: StillRegionChange,
}

impl GradedMovingClip {
    fn learned_metrics_clip(&self) -> LearnedMetricsClip {
        LearnedMetricsClip {
            reference: self.reference_frame_paths.clone(),
            capture: self.capture_frame_paths.clone(),
            frames_per_second: self.frames_per_second,
        }
    }
}

fn grade_the_moving_clip(
    manifest: &ReferenceSetManifest,
    clip_directory: &Path,
    (width, height): (u32, u32),
    reference_cache: &Path,
) -> Result<GradedMovingClip> {
    let frames_per_second = manifest
        .clip
        .as_ref()
        .map(|clip| clip.frames_per_second)
        .ok_or_else(|| anyhow::anyhow!("the manifest plans no moving clip"))?;
    let reference_frames = manifest.moving_clip_frames(EEVEE_KIND, width, height);
    anyhow::ensure!(
        !reference_frames.is_empty(),
        "the manifest has no EEVEE clip frames at {width}x{height}"
    );
    let reference_frame_paths = local_copies(&reference_frames, reference_cache)?;
    let mask_frames = manifest.moving_clip_frames(PRESENTER_MASK_KIND, width, height);
    let read_all = |paths: &[PathBuf]| {
        paths
            .iter()
            .map(|path| Rgba8Image::read_png(path))
            .collect::<Result<Vec<_>>>()
    };
    let reference_frames_read = read_all(&reference_frame_paths)?;
    let all_capture_frame_paths = png_files_in_name_order(clip_directory)?;
    let capture_start_frame = if all_capture_frame_paths.len() > reference_frames.len() {
        let reference_thumbnails: Vec<Vec<f64>> = reference_frames_read
            .iter()
            .map(|frame| luma_thumbnail(frame, CLIP_ALIGNMENT_SHRINK_FACTOR))
            .collect();
        let capture_thumbnails = all_capture_frame_paths
            .iter()
            .map(|path| {
                Ok(luma_thumbnail(
                    &Rgba8Image::read_png(path)?,
                    CLIP_ALIGNMENT_SHRINK_FACTOR,
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        best_aligned_capture_start(&reference_thumbnails, &capture_thumbnails)?
    } else {
        0
    };
    let capture_frame_paths: Vec<PathBuf> = all_capture_frame_paths
        .into_iter()
        .skip(capture_start_frame)
        .take(reference_frames.len())
        .collect();
    let scored_per_frame = if mask_frames.is_empty() {
        vec![ScoredPixels::every_pixel(width, height); reference_frames.len()]
    } else {
        read_all(&local_copies(&mask_frames, reference_cache)?)?
            .iter()
            .map(ScoredPixels::outside_the_presenter_mask)
            .collect()
    };
    let still_region_change = StillRegionChange::between(
        &reference_frames_read,
        &read_all(&capture_frame_paths)?,
        &scored_per_frame,
    )?;
    Ok(GradedMovingClip {
        reference_frame_paths,
        capture_frame_paths,
        capture_start_frame,
        frames_per_second,
        still_region_change,
    })
}

fn local_copies(pictures: &[&ReferencePicture], reference_cache: &Path) -> Result<Vec<PathBuf>> {
    pictures
        .iter()
        .map(|picture| picture.local_copy_in(reference_cache))
        .collect()
}

fn png_files_in_name_order(directory: &Path) -> Result<Vec<PathBuf>> {
    let mut png_files = Vec::new();
    for entry in
        std::fs::read_dir(directory).with_context(|| format!("reading {}", directory.display()))?
    {
        let path = entry?.path();
        if path.extension().is_some_and(|extension| extension == "png") {
            png_files.push(path);
        }
    }
    png_files.sort();
    Ok(png_files)
}

fn still_name(shot: &str, against: &str) -> String {
    format!("{shot}-{against}")
}

fn with_lpips(
    still_scores: Vec<StillScore>,
    learned: Option<&LearnedMetricsResult>,
) -> Vec<StillScore> {
    still_scores
        .into_iter()
        .map(|score| StillScore {
            lpips: learned.and_then(|learned| {
                learned
                    .stills
                    .get(&still_name(&score.shot, &score.against))
                    .copied()
            }),
            ..score
        })
        .collect()
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    serde_json::from_str(&text)
        .with_context(|| format!("{} does not hold what was asked for", path.display()))
}

/// The report as the lines a terminal shows.
fn report_summary(report: &RenderScoreReport) -> String {
    let mut summary = format!("render score at {}x{}\n", report.width, report.height);
    for still in &report.stills {
        let lpips = still
            .lpips
            .map_or_else(|| "-".to_owned(), |lpips| format!("{lpips:.4}"));
        summary.push_str(&format!(
            "  {:<8} vs {:<6}  FLIP {:.4}  SSIM {:.4}  LPIPS {lpips}\n",
            still.shot, still.against, still.flip, still.ssim
        ));
    }
    if let Some(clip) = &report.moving_clip {
        let jod = clip
            .color_video_vdp_jod
            .map_or_else(|| "-".to_owned(), |jod| format!("{jod:.3}"));
        summary.push_str(&format!(
            "  clip: {} frames from capture frame {}, still-region change {:.5} over {:.1}% of pixels, ColorVideoVDP {jod} JOD\n",
            clip.frame_count,
            clip.capture_start_frame,
            clip.still_region_change.mean_luma_change,
            clip.still_region_change.still_pixel_share * 100.0
        ));
    }
    if let Some(frame_times) = &report.frame_times {
        summary.push_str(&format!(
            "  frame time: median {:.2} ms, p99 {:.2} ms, worst {:.2} ms over {} frames, {:.1} fps on screen\n",
            frame_times.percentiles.median_ms,
            frame_times.percentiles.ninety_ninth_percentile_ms,
            frame_times.percentiles.worst_ms,
            frame_times.percentiles.frame_count,
            frame_times.on_screen_fps()
        ));
    }
    for timing in &report.node_timings {
        summary.push_str(&format!(
            "  {:<22} {:.2} ms\n",
            timing.name, timing.average_ms
        ));
    }
    summary
}

#[cfg(test)]
mod tests;
