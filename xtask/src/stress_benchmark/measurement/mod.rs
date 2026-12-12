// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a stress stream's frame records say about its measured window.

use std::collections::BTreeMap;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use super::SCENE_RENDER_FRAME_RECORD_MESSAGE;
use crate::render_score::moving_clip::{FrameTimeSpread, SCENE_RENDER_INTERVAL_MS};

/// A frame period past this many intervals is a gap: a frame that came late enough to be seen.
pub const GAP_INTERVALS: f64 = 1.5;

/// The frames in flight of an engine that waits on each graphics batch before it returns.
pub const FRAMES_IN_FLIGHT_OF_A_WAITED_BATCH: u32 = 1;

/// One frame Scene Render recorded to the project's log.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameRecord {
    /// The Scene Render node's run, which tells two Scene Render nodes of a stream apart.
    pub node_run_id: String,
    /// When the runtime took the record, nanoseconds since the Unix epoch.
    pub host_ns: u64,
    /// How long after the frame before it this one began; absent from a node's first frame.
    pub frame_period_ms: Option<f64>,
    pub whole_frame_ms: Option<f64>,
    pub cpu_ms_through_the_submit: Option<f64>,
    /// How long the frame's submission waited on the GPU.
    pub gpu_wait_ms: Option<f64>,
    /// The GPU's time on the frame's passes.
    pub gpu_ms: Option<f64>,
}

#[derive(Deserialize)]
struct LogLine {
    host_ts: u64,
    message: String,
    node_run_id: Option<String>,
    #[serde(default)]
    attrs: BTreeMap<String, serde_json::Value>,
}

impl FrameRecord {
    /// The frame record a line of `project.jsonl` holds, or `None` for any other record.
    pub fn from_log_line(line: &str) -> Result<Option<Self>> {
        let parsed: LogLine =
            serde_json::from_str(line).with_context(|| format!("a project log line: {line}"))?;
        if parsed.message != SCENE_RENDER_FRAME_RECORD_MESSAGE {
            return Ok(None);
        }
        let Some(node_run_id) = parsed.node_run_id else {
            return Ok(None);
        };
        let number = |name: &str| parsed.attrs.get(name).and_then(serde_json::Value::as_f64);
        Ok(Some(Self {
            node_run_id,
            host_ns: parsed.host_ts,
            frame_period_ms: number("frame_period_ms"),
            whole_frame_ms: number("whole_frame_ms"),
            cpu_ms_through_the_submit: number("cpu_ms_through_the_submit"),
            gpu_wait_ms: number("gpu_wait_ms"),
            gpu_ms: number("gpu_ms"),
        }))
    }
}

/// The median, 99th percentile and worst of a series, in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Spread {
    pub median_ms: f64,
    pub p99_ms: f64,
    pub worst_ms: f64,
}

impl From<FrameTimeSpread> for Spread {
    fn from(spread: FrameTimeSpread) -> Self {
        Self {
            median_ms: spread.median_ms,
            p99_ms: spread.ninety_ninth_percentile_ms,
            worst_ms: spread.worst_ms,
        }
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

/// One Scene Render node over the measured window.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SceneRenderMeasurement {
    pub node_run_id: String,
    pub frames: usize,
    pub frame_period: Spread,
    /// Frame periods longer than `GAP_INTERVALS` times Scene Render's interval.
    pub gaps: usize,
    pub gap_threshold_ms: f64,
    /// How long each frame's CPU waited on the GPU for its submission.
    pub cpu_wait: Spread,
    pub cpu_through_the_submit: Spread,
    pub whole_frame: Spread,
    pub gpu_time: Spread,
}

/// A stress stream's measured window.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StressStreamMeasurement {
    pub stream: String,
    /// The Vulkan device the runtime drew on, as it logged selecting it.
    pub device: Option<String>,
    pub measured_seconds: f64,
    pub scene_renders: Vec<SceneRenderMeasurement>,
    /// The GPU's time on every Scene Render's passes over the window's wall time; another
    /// node's GPU work, such as a model's, is not in it.
    pub scene_render_gpu_busy_share: f64,
    /// The most frames whose GPU work is outstanding at once. The engine waits on each graphics
    /// batch's GPU work before the batch returns, so it is 1; the frame records hold nothing
    /// that counts more.
    pub frames_in_flight: u32,
}

impl StressStreamMeasurement {
    /// The measurement of `stream`, drawn on `device`, from the records taken in
    /// `[window_start_ns, window_end_ns)`, refused unless each of its `scene_render_count` Scene
    /// Renders drew in it.
    pub fn of(
        stream: &str,
        device: Option<String>,
        records: &[FrameRecord],
        window_start_ns: u64,
        window_end_ns: u64,
        scene_render_count: usize,
    ) -> Result<Self> {
        anyhow::ensure!(
            window_end_ns > window_start_ns,
            "the measured window is empty"
        );
        let in_window: Vec<&FrameRecord> = records
            .iter()
            .filter(|record| (window_start_ns..window_end_ns).contains(&record.host_ns))
            .collect();
        let mut by_node: BTreeMap<&str, Vec<&FrameRecord>> = BTreeMap::new();
        for record in &in_window {
            by_node.entry(&record.node_run_id).or_default().push(record);
        }
        anyhow::ensure!(
            by_node.len() == scene_render_count,
            "{} of the stream's {scene_render_count} Scene Render(s) drew in the measured window",
            by_node.len()
        );
        let gap_threshold_ms = SCENE_RENDER_INTERVAL_MS * GAP_INTERVALS;
        let scene_renders = by_node
            .into_iter()
            .map(|(node_run_id, frames)| {
                let values = |pick: fn(&FrameRecord) -> Option<f64>| -> Vec<f64> {
                    frames.iter().filter_map(|frame| pick(frame)).collect()
                };
                let spread = |values: &[f64], what: &str| -> Result<Spread> {
                    Ok(FrameTimeSpread::of(values)
                        .with_context(|| format!("{node_run_id}'s {what} over the window"))?
                        .into())
                };
                let mut periods = values(|frame| frame.frame_period_ms);
                // A Scene Render that stopped drawing before the window ended has a period
                // running to its end, which no record of its own holds.
                let last_ns = frames
                    .iter()
                    .map(|frame| frame.host_ns)
                    .max()
                    .unwrap_or(window_start_ns);
                let since_its_last_frame_ms = (window_end_ns - last_ns) as f64 / 1e6;
                if since_its_last_frame_ms > gap_threshold_ms {
                    periods.push(since_its_last_frame_ms);
                }
                Ok(SceneRenderMeasurement {
                    node_run_id: node_run_id.to_owned(),
                    frames: frames.len(),
                    frame_period: spread(&periods, "frame period")?,
                    gaps: periods
                        .iter()
                        .filter(|period| **period > gap_threshold_ms)
                        .count(),
                    gap_threshold_ms,
                    cpu_wait: spread(&values(|frame| frame.gpu_wait_ms), "CPU wait on the GPU")?,
                    cpu_through_the_submit: spread(
                        &values(|frame| frame.cpu_ms_through_the_submit),
                        "CPU time through the submit",
                    )?,
                    whole_frame: spread(&values(|frame| frame.whole_frame_ms), "whole frame")?,
                    gpu_time: spread(&values(|frame| frame.gpu_ms), "GPU time")?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let window_ms = (window_end_ns - window_start_ns) as f64 / 1e6;
        let gpu_ms: f64 = in_window.iter().filter_map(|record| record.gpu_ms).sum();
        Ok(Self {
            stream: stream.to_owned(),
            device,
            measured_seconds: window_ms / 1000.0,
            scene_renders,
            scene_render_gpu_busy_share: gpu_ms / window_ms,
            frames_in_flight: FRAMES_IN_FLIGHT_OF_A_WAITED_BATCH,
        })
    }

    /// The measurement as lines to print.
    pub fn report(&self) -> String {
        let mut lines = vec![format!(
            "{} on {}: {:.1} s measured, the GPU busy on Scene Render {:.0}%, frames in flight {} \
             (each batch waits on its GPU work)",
            self.stream,
            self.device.as_deref().unwrap_or("an unnamed device"),
            self.measured_seconds,
            self.scene_render_gpu_busy_share * 100.0,
            self.frames_in_flight
        )];
        for (index, render) in self.scene_renders.iter().enumerate() {
            lines.push(format!(
                "  Scene Render {} ({} frames), median / p99 / worst ms:",
                index + 1,
                render.frames
            ));
            lines.push(format!(
                "    {:<22}{}",
                format!("gaps over {:.0} ms", render.gap_threshold_ms),
                render.gaps
            ));
            for (label, spread) in [
                ("frame period", &render.frame_period),
                ("CPU wait on the GPU", &render.cpu_wait),
                ("CPU through submit", &render.cpu_through_the_submit),
                ("whole frame", &render.whole_frame),
                ("GPU time", &render.gpu_time),
            ] {
                lines.push(format!("    {label:<22}{spread}"));
            }
        }
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests;
