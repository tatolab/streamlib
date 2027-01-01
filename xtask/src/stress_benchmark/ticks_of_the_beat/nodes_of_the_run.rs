// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The nodes of a run, each named by its type: the log names a node by a run id of that run, and
//! the start of its helper process says which type that is.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::Result;

use super::super::records::records_in;
use super::FrameProgramTickRecords;

impl FrameProgramTickRecords {
    /// The records in `log`, a project's `project.jsonl`, each node named by its type.
    pub fn in_the_log(log: &Path) -> Result<Self> {
        let mut records = Self {
            started: records_in(log)?,
            answered: records_in(log)?,
            submissions: records_in(log)?,
            waits: records_in(log)?,
            dropped: records_in(log)?,
        };
        records.name_each_node_by_its_type();
        Ok(records)
    }

    /// Name each node by its type, and by its run id too where the run has another of the type; a
    /// node with no helper process started keeps its run id.
    pub(super) fn name_each_node_by_its_type(&mut self) {
        let mut nodes_of_each_type: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for started in &self.started {
            nodes_of_each_type
                .entry(started.node_type.clone())
                .or_default()
                .insert(started.node.clone());
        }
        let mut names: BTreeMap<String, String> = BTreeMap::new();
        for (node_type, nodes) in nodes_of_each_type {
            let is_the_only_one = nodes.len() == 1;
            for node in nodes {
                let name = if is_the_only_one {
                    node_type.clone()
                } else {
                    format!("{node_type} ({node})")
                };
                names.insert(node, name);
            }
        }
        let started = self.started.iter_mut().map(|record| &mut record.node);
        let answered = self.answered.iter_mut().map(|record| &mut record.node);
        let waited = self.waits.iter_mut().map(|record| &mut record.node);
        let carried = self
            .submissions
            .iter_mut()
            .flat_map(|record| record.carries.iter_mut().map(|(node, _)| node));
        for node in started.chain(answered).chain(waited).chain(carried) {
            if let Some(name) = names.get(node) {
                node.clone_from(name);
            }
        }
    }

    /// The nodes of `node_types`; refused when the run has none of one of the types, or one of
    /// the nodes answers a tick of the beat, which it is said not to be on.
    pub(super) fn nodes_off_the_beat(&self, node_types: &[String]) -> Result<BTreeSet<&str>> {
        let mut off_the_beat = BTreeSet::new();
        for node_type in node_types {
            let mut has_a_node = false;
            for started in &self.started {
                if started.node_type == *node_type {
                    has_a_node = true;
                    off_the_beat.insert(started.node.as_str());
                }
            }
            anyhow::ensure!(
                has_a_node,
                "the run has no node of the type {node_type}, which the stress set names off the \
                 beat"
            );
        }
        for answer in &self.answered {
            if let Some(beat_tick) = answer.beat_tick
                && off_the_beat.contains(answer.node.as_str())
            {
                anyhow::bail!(
                    "the stress set names the node {} off the beat, and it answered tick \
                     {beat_tick} of it",
                    answer.node
                );
            }
        }
        Ok(off_the_beat)
    }
}
