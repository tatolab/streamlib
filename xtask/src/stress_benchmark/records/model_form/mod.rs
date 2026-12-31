// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which form each AI model of a stress project ran in, compiled or in PyTorch, as the SDK's
//! `compiled_model` records it, so timings of the two are not taken for each other.

use std::collections::BTreeMap;
use std::fmt::{Display, Formatter};

use anyhow::Result;

use super::{LogLine, LogRecord, TakenAtAMoment};

const RUNS_COMPILED: &str = "model runs compiled";
const RUNS_IN_PYTORCH: &str = "model runs in PyTorch";

/// The form a model took on, as its node recorded it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelFormRecord {
    node_run_id: String,
    host_ns: u64,
    model: String,
    form: ModelForm,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ModelForm {
    Compiled { compiler: String },
    PyTorch { because: String },
}

impl Display for ModelFormRecord {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        let model = &self.model;
        match &self.form {
            ModelForm::Compiled { compiler } => {
                write!(formatter, "{model} ran compiled with {compiler}")
            }
            ModelForm::PyTorch { because } => {
                write!(formatter, "{model} ran in PyTorch: {because}")
            }
        }
    }
}

impl LogRecord for ModelFormRecord {
    /// What both messages begin with.
    const MESSAGE: &'static str = "model runs ";

    fn from_log_line(line: &str) -> Result<Option<Self>> {
        let word = |parsed: &LogLine, key: &str| {
            parsed
                .attrs
                .get(key)
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        };
        let (parsed, form) = if let Some(parsed) = LogLine::of(line, RUNS_COMPILED)? {
            let compiler = word(&parsed, "compiler").unwrap_or_default();
            (parsed, ModelForm::Compiled { compiler })
        } else if let Some(parsed) = LogLine::of(line, RUNS_IN_PYTORCH)? {
            let because = word(&parsed, "because").unwrap_or_default();
            (parsed, ModelForm::PyTorch { because })
        } else {
            return Ok(None);
        };
        let (Some(model), Some(node_run_id)) = (word(&parsed, "model"), parsed.node_run_id) else {
            return Ok(None);
        };
        Ok(Some(Self {
            node_run_id,
            host_ns: parsed.host_ts,
            model,
            form,
        }))
    }
}

impl TakenAtAMoment for ModelFormRecord {
    fn host_ns(&self) -> u64 {
        self.host_ns
    }
}

/// The form each node's model had at `ended_ns`, in the order of the nodes' run ids.
pub fn each_model_s_form_at(ended_ns: u64, records: &[ModelFormRecord]) -> Vec<&ModelFormRecord> {
    let mut latest: BTreeMap<(&str, &str), &ModelFormRecord> = BTreeMap::new();
    for record in records.iter().filter(|record| record.host_ns < ended_ns) {
        latest.insert((&record.node_run_id, &record.model), record);
    }
    latest.into_values().collect()
}

#[cfg(test)]
mod tests;
