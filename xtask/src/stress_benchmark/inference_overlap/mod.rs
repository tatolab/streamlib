// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! When a model node's inference overlaps each Scene Render's submissions, from the spans both
//! record on the engine's monotonic clock, and the trace that lays them side by side.

use std::collections::BTreeMap;

use anyhow::{Context, Result};
use serde::Serialize;

use super::measurement::Spread;
use super::records::{FrameRecord, InferenceRecord, MeasuredWindow, Span};

/// How one model's inference fell against one Scene Render's submissions over the measured
/// window.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct InferenceOverlap {
    pub model: String,
    /// The model node's place among the model's nodes, counted from 1 in the order each first
    /// recorded an inference.
    pub model_node: usize,
    /// The Scene Render's place among the project's, as its measurement names it.
    pub scene_render: usize,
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

/// The place of each Scene Render and each model node of a run, counted from 1 in the order each
/// first recorded over the whole run: the same from run to run, where a node's run id is not.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NodePlaces {
    /// Each Scene Render's place, by its run id.
    scene_renders: BTreeMap<String, usize>,
    /// Each model node's place among the nodes of its model, by model, then run id.
    model_nodes: BTreeMap<String, BTreeMap<String, usize>>,
}

impl NodePlaces {
    /// The places of the nodes that wrote `frames` and `inferences`, every record of the run.
    pub fn of(frames: &[FrameRecord], inferences: &[InferenceRecord]) -> Self {
        let scene_renders = places_in_the_order_first_recorded(
            frames
                .iter()
                .map(|frame| (frame.node_run_id.as_str(), frame.host_ns)),
        );
        let mut inferences_by_model: BTreeMap<&str, Vec<(&str, u64)>> = BTreeMap::new();
        for inference in inferences {
            inferences_by_model
                .entry(&inference.model)
                .or_default()
                .push((&inference.node_run_id, inference.host_ns));
        }
        let model_nodes = inferences_by_model
            .into_iter()
            .map(|(model, records)| {
                (
                    model.to_owned(),
                    places_in_the_order_first_recorded(records.into_iter()),
                )
            })
            .collect();
        Self {
            scene_renders,
            model_nodes,
        }
    }

    /// The place of the Scene Render `node_run_id`; `None` for one that wrote no record.
    pub fn scene_render(&self, node_run_id: &str) -> Option<usize> {
        self.scene_renders.get(node_run_id).copied()
    }

    /// The place of `model`'s node `node_run_id`; `None` for one that recorded no inference.
    pub fn model_node(&self, model: &str, node_run_id: &str) -> Option<usize> {
        self.model_nodes.get(model)?.get(node_run_id).copied()
    }
}

/// The place of each node, counted from 1 in the order of its first record, ties broken by run
/// id; each record is its node's run id and its `host_ts`.
fn places_in_the_order_first_recorded<'record>(
    records: impl Iterator<Item = (&'record str, u64)>,
) -> BTreeMap<String, usize> {
    let mut first_ns: BTreeMap<&str, u64> = BTreeMap::new();
    for (node_run_id, host_ns) in records {
        first_ns
            .entry(node_run_id)
            .and_modify(|first| *first = (*first).min(host_ns))
            .or_insert(host_ns);
    }
    let mut in_order: Vec<(&str, u64)> = first_ns.into_iter().collect();
    in_order.sort_by_key(|(node_run_id, first)| (*first, *node_run_id));
    in_order
        .into_iter()
        .enumerate()
        .map(|(index, (node_run_id, _))| (node_run_id.to_owned(), index + 1))
        .collect()
}

/// A row of the inference trace: a Scene Render's submissions, or a model node's inferences,
/// each named by its place.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum TraceRow {
    SceneRender(usize),
    ModelNode { model: String, place: usize },
}

impl std::fmt::Display for TraceRow {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SceneRender(place) => write!(formatter, "Scene Render {place}"),
            Self::ModelNode { model, place } => write!(formatter, "{model} {place}"),
        }
    }
}

fn milliseconds_of_ns(ns: u64) -> f64 {
    ns as f64 / 1e6
}

/// The `inferences` of the measured `window`: each logged in it, and each that ran during one
/// of its `frames`' submissions wherever its record was logged, as one that ended after the
/// window did still overlaps the submissions in it.
pub fn inferences_of_the_window<'record>(
    window: &MeasuredWindow,
    frames: &[&FrameRecord],
    inferences: &'record [InferenceRecord],
) -> Vec<&'record InferenceRecord> {
    let submissions: Vec<Span> = frames.iter().filter_map(|frame| frame.submission).collect();
    inferences
        .iter()
        .filter(|inference| {
            window.holds(inference.host_ns)
                || submissions
                    .iter()
                    .any(|submission| submission.overlap_ns(&inference.ran) > 0)
        })
        .collect()
}

/// Each model node's overlap with each Scene Render's submissions, from the `frames` and the
/// `inferences` of the measured window, each node named by its place in `places`; none when no
/// model recorded an inference.
pub fn inference_overlaps(
    frames: &[&FrameRecord],
    inferences: &[&InferenceRecord],
    places: &NodePlaces,
) -> Result<Vec<InferenceOverlap>> {
    let mut submissions_by_render: BTreeMap<usize, Vec<Span>> = BTreeMap::new();
    for frame in frames {
        if let Some(submission) = frame.submission {
            submissions_by_render
                .entry(places.scene_render(&frame.node_run_id).unwrap_or_default())
                .or_default()
                .push(submission);
        }
    }
    let mut runs_by_model_node: BTreeMap<(&str, usize), Vec<Span>> = BTreeMap::new();
    for inference in inferences {
        runs_by_model_node
            .entry((
                &inference.model,
                places
                    .model_node(&inference.model, &inference.node_run_id)
                    .unwrap_or_default(),
            ))
            .or_default()
            .push(inference.ran);
    }
    let mut overlaps = Vec::new();
    for ((model, model_node), runs) in &runs_by_model_node {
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
                model_node: *model_node,
                scene_render: *scene_render,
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
/// which Perfetto and `chrome://tracing` open: one row for each Scene Render and each model
/// node, in microseconds from the first span, each node named by its place in `places`.
pub fn chrome_trace(
    frames: &[&FrameRecord],
    inferences: &[&InferenceRecord],
    places: &NodePlaces,
) -> serde_json::Value {
    let mut rows: BTreeMap<TraceRow, Vec<Span>> = BTreeMap::new();
    for frame in frames {
        if let Some(submission) = frame.submission {
            rows.entry(TraceRow::SceneRender(
                places.scene_render(&frame.node_run_id).unwrap_or_default(),
            ))
            .or_default()
            .push(submission);
        }
    }
    for inference in inferences {
        rows.entry(TraceRow::ModelNode {
            model: inference.model.clone(),
            place: places
                .model_node(&inference.model, &inference.node_run_id)
                .unwrap_or_default(),
        })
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
        let row = row.to_string();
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
