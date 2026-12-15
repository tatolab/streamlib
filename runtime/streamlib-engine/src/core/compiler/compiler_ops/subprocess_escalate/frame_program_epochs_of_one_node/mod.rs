// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The id and the latest epoch of each frame program one node declared, kept
//! for the node rather than for its helper, so a program a respawned helper
//! declares again keeps its id and goes on counting its epochs where the
//! helper before it stopped.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

/// The id the next frame program declared in this process is numbered:
/// unique across every project and node, never reused.
static NEXT_FRAME_PROGRAM_ID: AtomicU64 = AtomicU64::new(1);

/// The id a frame program of one node is numbered, and the epoch of its
/// latest declaration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FrameProgramNumbered {
    pub(crate) program_id: u64,
    pub(crate) epoch: u32,
}

/// The programs one node declared, by name: the node of the project whose
/// helper declares them, and each program's id and latest epoch.
#[derive(Debug, Default)]
pub(crate) struct FrameProgramEpochsOfOneNode {
    /// The project the node is loaded in, by its tag; `None` for a helper no
    /// project's node spawned.
    project_tag: Option<u32>,
    node_id: String,
    by_program_name: Mutex<HashMap<String, FrameProgramNumbered>>,
}

impl FrameProgramEpochsOfOneNode {
    /// The programs of the node `node_id` of the project tagged
    /// `project_tag`, with no program declared.
    pub(crate) fn of_the_node(project_tag: Option<u32>, node_id: String) -> Self {
        Self {
            project_tag,
            node_id,
            by_program_name: Mutex::new(HashMap::new()),
        }
    }

    /// How a refusal or a log names the program `program_name` of this node:
    /// its project, its node and its name.
    pub(crate) fn identity_of(&self, program_name: &str) -> String {
        match self.project_tag {
            Some(project_tag) => format!(
                "frame program `{program_name}` of node `{}` of project {project_tag}",
                self.node_id
            ),
            None => format!("frame program `{program_name}` of node `{}`", self.node_id),
        }
    }

    /// The program `program_name` numbered for a new declaration: its id,
    /// minted the first time the node declares the name, and the epoch after
    /// its latest, the first being 1. Refused once the name's epochs have
    /// run past what a `u32` counts.
    pub(crate) fn number_a_new_declaration_of(
        &self,
        program_name: &str,
    ) -> crate::core::error::Result<FrameProgramNumbered> {
        let mut by_program_name = self
            .by_program_name
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let numbered = match by_program_name.get(program_name) {
            Some(latest) => FrameProgramNumbered {
                program_id: latest.program_id,
                epoch: latest.epoch.checked_add(1).ok_or_else(|| {
                    crate::core::error::Error::GpuError(format!(
                        "{} has been declared {} times, as many as its epochs count",
                        self.identity_of(program_name),
                        latest.epoch
                    ))
                })?,
            },
            None => FrameProgramNumbered {
                program_id: NEXT_FRAME_PROGRAM_ID.fetch_add(1, Ordering::Relaxed),
                epoch: 1,
            },
        };
        by_program_name.insert(program_name.to_string(), numbered);
        Ok(numbered)
    }

    /// The program `program_name` as last numbered; `None` for a name the
    /// node has not declared.
    pub(crate) fn latest_of(&self, program_name: &str) -> Option<FrameProgramNumbered> {
        self.by_program_name
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(program_name)
            .copied()
    }
}

#[cfg(test)]
mod tests;
