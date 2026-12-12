// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! When a model node's inference overlaps each Scene Render's submissions, from the spans both
//! record on the engine's monotonic clock, and the trace that lays them side by side.

use std::collections::BTreeMap;

use anyhow::{Context, Result};
use serde::Serialize;

use super::measurement::Spread;
use super::records::{FrameRecord, InferenceRecord, Span};

/// How one model's inference fell against one Scene Render's submissions over the measured
/// window.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct InferenceOverlap {
    pub model: String,
    /// The Scene Render node's run.
    pub scene_render: String,
    pub inferences: usize,
    pub inference_time: Spread,
    /// The Scene Render's submissions in the window, and those an inference ran during.
    pub submissions: usize,
    pub submissions_overlapped: usize,
    /// How much of each overlapped submission an inference ran during.
    pub overlap_per_overlapped_submission: Option<Spread>,
    /// The share of the model's inference time spent during one of the Scene Render's
    /// submissions; a Scene Render's own submissions never overlap one another, so this is at
    /// most 1.
    pub share_of_inference_time_overlapping: f64,
}

fn milliseconds_of_ns(ns: u64) -> f64 {
    ns as f64 / 1e6
}

/// Each model's overlap with each Scene Render's submissions, from the `frames` and the
/// `inferences` of the measured window; none when no model recorded an inference.
pub fn inference_overlaps(
    frames: &[&FrameRecord],
    inferences: &[&InferenceRecord],
) -> Result<Vec<InferenceOverlap>> {
    let mut submissions_by_render: BTreeMap<&str, Vec<Span>> = BTreeMap::new();
    for frame in frames {
        if let Some(submission) = frame.submission {
            submissions_by_render
                .entry(&frame.node_run_id)
                .or_default()
                .push(submission);
        }
    }
    let mut runs_by_model: BTreeMap<&str, Vec<Span>> = BTreeMap::new();
    for inference in inferences {
        runs_by_model
            .entry(&inference.model)
            .or_default()
            .push(inference.ran);
    }
    let mut overlaps = Vec::new();
    for (model, runs) in &runs_by_model {
        let durations_ms: Vec<f64> = runs
            .iter()
            .map(|run| milliseconds_of_ns(run.duration_ns()))
            .collect();
        let inference_time: Spread = Spread::of_any(&durations_ms)
            .with_context(|| format!("{model}'s inference time"))?
            .context("a model with no inference is not listed")?;
        let inference_ns: u64 = runs.iter().map(Span::duration_ns).sum();
        for (scene_render, submissions) in &submissions_by_render {
            let overlap_of_each_submission_ns: Vec<u64> = submissions
                .iter()
                .map(|submission| runs.iter().map(|run| submission.overlap_ns(run)).sum())
                .collect();
            let overlapped_ms: Vec<f64> = overlap_of_each_submission_ns
                .iter()
                .filter(|overlap_ns| **overlap_ns > 0)
                .map(|overlap_ns| milliseconds_of_ns(*overlap_ns))
                .collect();
            let overlapping_ns: u64 = overlap_of_each_submission_ns.iter().sum();
            overlaps.push(InferenceOverlap {
                model: (*model).to_owned(),
                scene_render: (*scene_render).to_owned(),
                inferences: runs.len(),
                inference_time,
                submissions: submissions.len(),
                submissions_overlapped: overlapped_ms.len(),
                overlap_per_overlapped_submission: Spread::of_any(&overlapped_ms)?,
                share_of_inference_time_overlapping: if inference_ns > 0 {
                    overlapping_ns as f64 / inference_ns as f64
                } else {
                    0.0
                },
            });
        }
    }
    Ok(overlaps)
}

/// The window's Scene Render submissions and model inferences as a Chrome trace event file,
/// which Perfetto and `chrome://tracing` open: one row for each Scene Render and each model, in
/// microseconds from the first span.
pub fn chrome_trace(frames: &[&FrameRecord], inferences: &[&InferenceRecord]) -> serde_json::Value {
    let mut rows: BTreeMap<String, Vec<Span>> = BTreeMap::new();
    for frame in frames {
        if let Some(submission) = frame.submission {
            rows.entry(format!("Scene Render {}", frame.node_run_id))
                .or_default()
                .push(submission);
        }
    }
    for inference in inferences {
        rows.entry(inference.model.clone())
            .or_default()
            .push(inference.ran);
    }
    let first_ns = rows
        .values()
        .flatten()
        .map(Span::began_ns)
        .min()
        .unwrap_or_default();
    let mut events = Vec::new();
    for (thread, (row, spans)) in rows.iter().enumerate() {
        events.push(serde_json::json!({
            "name": "thread_name", "ph": "M", "pid": 1, "tid": thread,
            "args": {"name": row},
        }));
        for span in spans {
            events.push(serde_json::json!({
                "name": row, "ph": "X", "pid": 1, "tid": thread,
                "ts": (span.began_ns() - first_ns) as f64 / 1e3,
                "dur": span.duration_ns() as f64 / 1e3,
            }));
        }
    }
    serde_json::json!({ "traceEvents": events, "displayTimeUnit": "ms" })
}

#[cfg(test)]
mod tests;
