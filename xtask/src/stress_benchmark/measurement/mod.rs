// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a stress project's frame records say about its measured window.

use std::collections::BTreeMap;

use anyhow::{Context, Result};
use serde::Serialize;

use super::inference_overlap::{
    InferenceOverlap, NodePlaces, inference_overlaps, inferences_of_the_window,
};
use super::pacing::StressPacing;
use super::records::{FrameRecord, InferenceRecord, MeasuredWindow, SubmissionSplit};
use super::ticks_of_the_beat::TicksOfTheBeatReading;
use crate::render_score::moving_clip::TimePercentiles;

/// The median, 99th percentile and worst of a series, in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Spread {
    pub median_ms: f64,
    pub p99_ms: f64,
    pub worst_ms: f64,
}

impl From<TimePercentiles> for Spread {
    fn from(spread: TimePercentiles) -> Self {
        Self {
            median_ms: spread.median_ms,
            p99_ms: spread.ninety_ninth_percentile_ms,
            worst_ms: spread.worst_ms,
        }
    }
}

impl Spread {
    /// The spread of `values_ms`, or `None` for no values; refused for a value that is not a
    /// finite, non-negative time.
    pub fn of_any(values_ms: &[f64]) -> Result<Option<Self>> {
        if values_ms.is_empty() {
            return Ok(None);
        }
        Ok(Some(TimePercentiles::of(values_ms)?.into()))
    }
}

impl std::fmt::Display for Spread {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "{:.2} / {:.2} / {:.2}",
            self.median_ms, self.p99_ms, self.worst_ms
        )
    }
}

/// One part of the frames' submissions over the measured window.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct PartSpread {
    /// The part's name in [`SubmissionSplit::PARTS`].
    pub part: &'static str,
    #[serde(flatten)]
    pub spread: Spread,
}

/// The epochs of the frame program a Scene Render ran its frames with over the measured window,
/// from the frames whose record names one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct FrameProgramEpochs {
    pub first_epoch: u64,
    pub last_epoch: u64,
    /// The frames run with a higher epoch than the frame before them: each a declaration of the
    /// program again.
    pub rises: usize,
    pub frames: usize,
}

/// One Scene Render node over the measured window.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SceneRenderMeasurement {
    /// The Scene Render's place among the project's, counted from 1 in the order each first
    /// drew; the same from run to run, where its node's run id is not.
    pub scene_render: usize,
    pub frames: usize,
    /// The frame program's ticks dropped or refused between two frames drawn, by the numbers
    /// missing between the records; none when no record names its number. A frame drawn at a
    /// second try, without a part whose textures were refused, leaves one; a frame whose
    /// declaration was refused leaves none.
    pub ticks_not_run: Option<u64>,
    /// The most of the node's frames on the GPU as one of them was answered; none when no record
    /// says.
    pub most_frames_in_flight: Option<u64>,
    pub frame_period: Spread,
    /// Frame periods longer than the pacing's gap threshold; none for an unpaced run.
    pub gaps: Option<usize>,
    pub gap_threshold_ms: Option<f64>,
    /// How long the engine blocked on the GPU's work for the node from each frame to the next,
    /// wherever it waited.
    pub cpu_wait: Spread,
    pub cpu_through_the_submit: Spread,
    pub whole_frame: Spread,
    /// Each frame's whole frame less what its submission blocked on the GPU. A wait anywhere else
    /// in the frame stays in it. None for a version whose records do not time that apart.
    pub cpu_off_the_wait: Option<Spread>,
    pub gpu_time: Spread,
    /// The median CPU wait on the GPU over the median GPU time.
    pub cpu_wait_over_gpu_time: Option<f64>,
    /// The frame program's epochs, when a record names one.
    pub frame_program: Option<FrameProgramEpochs>,
    /// Each part of the frames' submissions the records name, in [`SubmissionSplit::PARTS`]'s
    /// order.
    pub submission_split: Vec<PartSpread>,
}

/// A stress project's measured window.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StressProjectMeasurement {
    pub stress_project: String,
    /// How the project's frames were paced.
    pub pacing: StressPacing,
    /// The Vulkan device the runtime drew on, as it logged selecting it.
    pub device: Option<String>,
    pub measured_seconds: f64,
    pub scene_renders: Vec<SceneRenderMeasurement>,
    /// The GPU's time on every Scene Render's passes over the window's wall time; another
    /// node's GPU work, such as a model's, is not in it.
    pub scene_render_gpu_busy_share: f64,
    /// How each model node's inference fell against each Scene Render's submissions, for each
    /// model that recorded its inferences.
    pub inference_overlap: Vec<InferenceOverlap>,
    /// Each other process seen computing on the GPU over the measured window.
    pub gpu_shared_with: Vec<String>,
    /// What each tick of the beat cost, when the run was asked to read it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ticks_of_the_beat: Option<Box<TicksOfTheBeatReading>>,
}

impl StressProjectMeasurement {
    /// The measurement of `stress_project`, drawn on `device` as `pacing` paced it, from the
    /// frame and inference records taken in `window`, refused unless each of its
    /// `scene_render_count` Scene Renders drew in it.
    pub fn of(
        stress_project: &str,
        device: Option<String>,
        records: &[FrameRecord],
        inferences: &[InferenceRecord],
        window: &MeasuredWindow,
        scene_render_count: usize,
        pacing: StressPacing,
    ) -> Result<Self> {
        let in_window = window.select(records);
        let mut by_node: BTreeMap<&str, Vec<&FrameRecord>> = BTreeMap::new();
        for record in &in_window {
            by_node.entry(&record.node_run_id).or_default().push(record);
        }
        anyhow::ensure!(
            by_node.len() == scene_render_count,
            "{} of the project's {scene_render_count} Scene Render(s) drew in the measured window",
            by_node.len()
        );
        // A node's run id differs on every run; the order the Scene Renders first drew in over
        // the whole run does not.
        let places = NodePlaces::of(records, inferences);
        let mut in_the_order_they_drew: Vec<(&str, Vec<&FrameRecord>)> =
            by_node.into_iter().collect();
        in_the_order_they_drew.sort_by_key(|(node_run_id, _)| places.scene_render(node_run_id));
        let scene_renders = in_the_order_they_drew
            .into_iter()
            .map(|(node_run_id, frames)| {
                scene_render_over(
                    places.scene_render(node_run_id).unwrap_or_default(),
                    node_run_id,
                    &frames,
                    window,
                    pacing,
                )
            })
            .collect::<Result<Vec<_>>>()?;
        let gpu_ms: f64 = in_window
            .iter()
            .flat_map(|record| record.gpu_ms_of_each_frame_arrived())
            .sum();
        Ok(Self {
            stress_project: stress_project.to_owned(),
            pacing,
            device,
            measured_seconds: window.duration_ms() / 1000.0,
            scene_renders,
            scene_render_gpu_busy_share: gpu_ms / window.duration_ms(),
            inference_overlap: inference_overlaps(
                &in_window,
                &inferences_of_the_window(window, &in_window, inferences),
                &places,
            )?,
            gpu_shared_with: Vec::new(),
            ticks_of_the_beat: None,
        })
    }

    /// The measurement as lines to print.
    pub fn report(&self) -> String {
        let mut lines = vec![format!(
            "{} on {}: {:.1} s measured, the GPU busy on Scene Render {:.0}%",
            self.stress_project,
            self.device.as_deref().unwrap_or("an unnamed device"),
            self.measured_seconds,
            self.scene_render_gpu_busy_share * 100.0
        )];
        for (index, render) in self.scene_renders.iter().enumerate() {
            lines.push(format!(
                "  Scene Render {} ({} frames), median / p99 / worst ms:",
                index + 1,
                render.frames
            ));
            for (label, count) in [
                ("ticks not run", render.ticks_not_run),
                ("most frames in flight", render.most_frames_in_flight),
            ] {
                if let Some(count) = count {
                    lines.push(format!("    {label:<22}{count}"));
                }
            }
            if let (Some(gaps), Some(gap_threshold_ms)) = (render.gaps, render.gap_threshold_ms) {
                lines.push(format!(
                    "    {:<22}{gaps}",
                    format!("gaps over {gap_threshold_ms:.0} ms")
                ));
            }
            for (label, spread) in [
                ("frame period", Some(&render.frame_period)),
                ("CPU wait on the GPU", Some(&render.cpu_wait)),
                ("CPU through submit", Some(&render.cpu_through_the_submit)),
                ("whole frame", Some(&render.whole_frame)),
                ("CPU off the wait", render.cpu_off_the_wait.as_ref()),
                ("GPU time", Some(&render.gpu_time)),
            ] {
                if let Some(spread) = spread {
                    lines.push(format!("    {label:<22}{spread}"));
                }
            }
            if let Some(ratio) = render.cpu_wait_over_gpu_time {
                lines.push(format!("    {:<22}{ratio:.3}", "CPU wait / GPU time"));
            }
            if let Some(epochs) = &render.frame_program {
                lines.push(format!(
                    "    {:<22}{} to {}, rising on {} of {} frames",
                    "frame program epoch",
                    epochs.first_epoch,
                    epochs.last_epoch,
                    epochs.rises,
                    epochs.frames
                ));
            }
            if !render.submission_split.is_empty() {
                lines.push("    where each frame's submission spent its time:".to_owned());
                for PartSpread { part, spread } in &render.submission_split {
                    lines.push(format!("      {part:<20}{spread}"));
                }
            }
        }
        for overlap in &self.inference_overlap {
            lines.push(format!(
                "  {} {} beside Scene Render {} ({} inferences, {} ms): during {} of its {} \
                 submissions{}, {:.0}% of its inference time",
                overlap.model,
                overlap.model_node,
                overlap.scene_render,
                overlap.inferences,
                overlap.inference_time,
                overlap.submissions_overlapped,
                overlap.submissions,
                overlap
                    .overlap_per_overlapped_submission
                    .map_or_else(String::new, |spread| format!(", {spread} ms of each")),
                overlap.share_of_inference_time_overlapping * 100.0
            ));
        }
        if let Some(reading) = &self.ticks_of_the_beat {
            lines.extend(
                reading
                    .claims()
                    .into_iter()
                    .map(|claim| format!("  {}", claim.line)),
            );
        }
        lines.join("\n")
    }
}

/// The Scene Render `node_run_id`, placed `scene_render` among the project's, over `window`,
/// from its `frames` in it, as `pacing` paced them.
fn scene_render_over(
    scene_render: usize,
    node_run_id: &str,
    frames: &[&FrameRecord],
    window: &MeasuredWindow,
    pacing: StressPacing,
) -> Result<SceneRenderMeasurement> {
    let gap_threshold_ms = pacing.gap_threshold_ms();
    let values = |pick: fn(&FrameRecord) -> Option<f64>| -> Vec<f64> {
        frames.iter().filter_map(|frame| pick(frame)).collect()
    };
    let spread = |values: &[f64], what: &str| -> Result<Spread> {
        Ok(TimePercentiles::of(values)
            .with_context(|| format!("{node_run_id}'s {what} over the window"))?
            .into())
    };
    let mut periods = values(|frame| frame.frame_period_ms);
    // A Scene Render that stopped drawing before the window ended has a period running to its
    // end, which no record of its own holds: past the gap threshold of a paced run, or past
    // every period recorded of an unpaced one.
    let last_ns = frames
        .iter()
        .map(|frame| frame.host_ns)
        .max()
        .unwrap_or(window.start_ns());
    let since_its_last_frame_ms = (window.end_ns() - last_ns) as f64 / 1e6;
    let longest_recorded_ms = periods.iter().copied().fold(0.0, f64::max);
    if since_its_last_frame_ms > gap_threshold_ms.unwrap_or(longest_recorded_ms) {
        periods.push(since_its_last_frame_ms);
    }
    let submission_split = SubmissionSplit::PARTS
        .iter()
        .filter_map(|part| {
            let times: Vec<f64> = frames
                .iter()
                .filter_map(|frame| (part.read)(&frame.submission_split))
                .collect();
            Spread::of_any(&times)
                .with_context(|| format!("{node_run_id}'s {} over the window", part.name))
                .transpose()
                .map(|spread| {
                    spread.map(|spread| PartSpread {
                        part: part.name,
                        spread,
                    })
                })
        })
        .collect::<Result<Vec<_>>>()?;
    anyhow::ensure!(
        frames.iter().any(|frame| frame.cpu_wait_ms.is_some())
            || frames
                .iter()
                .all(|frame| frame.submit_to_answer_ms.is_none()),
        "the version measured is too old for this benchmark: {node_run_id}'s records time each \
         frame's submission (gpu_wait_ms) and not every wait on the GPU \
         (host_waits_on_gpu_work_ms), which is what the CPU wait counts; measure it with its own \
         checkout's benchmark"
    );
    let cpu_wait = spread(
        &values(|frame| frame.cpu_wait_ms),
        "CPU wait on the GPU, host_waits_on_gpu_work_ms in the records",
    )?;
    let gpu_times: Vec<f64> = frames
        .iter()
        .flat_map(|frame| frame.gpu_ms_of_each_frame_arrived())
        .collect();
    let gpu_time = spread(&gpu_times, "GPU time")?;
    Ok(SceneRenderMeasurement {
        scene_render,
        frames: frames.len(),
        ticks_not_run: ticks_not_run_between(frames),
        most_frames_in_flight: frames
            .iter()
            .filter_map(|frame| frame.frames_in_flight)
            .max(),
        frame_period: spread(&periods, "frame period")?,
        gaps: gap_threshold_ms.map(|threshold_ms| {
            periods
                .iter()
                .filter(|period| **period > threshold_ms)
                .count()
        }),
        gap_threshold_ms,
        cpu_wait,
        cpu_through_the_submit: spread(
            &values(|frame| frame.cpu_ms_through_the_submit),
            "CPU time through the submit",
        )?,
        whole_frame: spread(&values(|frame| frame.whole_frame_ms), "whole frame")?,
        // The two are timed apart, so a frame spent wholly waiting can read a hair below zero.
        cpu_off_the_wait: Spread::of_any(&values(|frame| {
            Some((frame.whole_frame_ms? - frame.blocked_in_its_submission_ms?).max(0.0))
        }))
        .with_context(|| format!("{node_run_id}'s CPU time off the wait over the window"))?,
        gpu_time,
        cpu_wait_over_gpu_time: (gpu_time.median_ms > 0.0)
            .then(|| cpu_wait.median_ms / gpu_time.median_ms),
        frame_program: frame_program_epochs_of(frames),
        submission_split,
    })
}

/// The frame program's numbers missing between the records of `frames`, from those whose record
/// names one; `None` when none does.
fn ticks_not_run_between(frames: &[&FrameRecord]) -> Option<u64> {
    let ticks: Vec<u64> = frames
        .iter()
        .filter_map(|frame| frame.frame_program_tick)
        .collect();
    if ticks.is_empty() {
        return None;
    }
    Some(
        ticks
            .windows(2)
            .map(|pair| pair[1].saturating_sub(pair[0]).saturating_sub(1))
            .sum(),
    )
}

/// The frame program's epochs over `frames`, in the order the log holds them, which is the order
/// they were drawn in, from those whose record names one; `None` when none does.
fn frame_program_epochs_of(frames: &[&FrameRecord]) -> Option<FrameProgramEpochs> {
    let mut epochs = frames.iter().filter_map(|frame| frame.frame_program_epoch);
    let first_epoch = epochs.next()?;
    let mut counted = FrameProgramEpochs {
        first_epoch,
        last_epoch: first_epoch,
        rises: 0,
        frames: 1,
    };
    for epoch in epochs {
        if epoch > counted.last_epoch {
            counted.rises += 1;
        }
        counted.last_epoch = epoch;
        counted.frames += 1;
    }
    Some(counted)
}

/// Each frame of `frames` and where its submission spent its time, one tab-separated line a
/// frame under a header, in milliseconds. The last column holds the GPU time of every earlier
/// frame that arrived with it, none or several where frames overlap.
pub fn each_frame_table(frames: &[&FrameRecord]) -> String {
    let header: Vec<&str> = [
        "scene render",
        "host time ns",
        "frame period",
        "whole frame",
    ]
    .into_iter()
    .chain(SubmissionSplit::PARTS.iter().map(|part| part.name))
    .chain(["GPU times arrived"])
    .collect();
    let mut lines = vec![header.join("\t")];
    let milliseconds = |value: Option<f64>| value.map_or_else(String::new, |ms| format!("{ms:.3}"));
    for frame in frames {
        let mut columns = vec![
            frame.node_run_id.clone(),
            frame.host_ns.to_string(),
            milliseconds(frame.frame_period_ms),
            milliseconds(frame.whole_frame_ms),
        ];
        columns.extend(
            SubmissionSplit::PARTS
                .iter()
                .map(|part| milliseconds((part.read)(&frame.submission_split))),
        );
        let gpu_times_arrived: Vec<String> = frame
            .gpu_ms_of_each_frame_arrived()
            .map(|ms| milliseconds(Some(ms)))
            .collect();
        columns.push(gpu_times_arrived.join(" "));
        lines.push(columns.join("\t"));
    }
    lines.join("\n") + "\n"
}

#[cfg(test)]
mod tests;
