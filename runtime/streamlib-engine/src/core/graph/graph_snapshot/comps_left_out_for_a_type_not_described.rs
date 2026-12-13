// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! An open project's root with each comp it places that names a node type its node code did
//! not describe left out, so the rest of the project runs.

use std::collections::HashSet;

use streamlib_project_repository::CompThatDoesNotRead;

use super::{GraphSnapshot, GraphSnapshotNode};
use crate::core::descriptors::NodeClassImportPath;

impl GraphSnapshot {
    /// This project root with each comp it places that names a type of `not_described`, at any
    /// level, left out and recorded among the comps that do not read, naming its node of that
    /// type and `why_its_node_code_did_not_describe` it. `None` when this graph is no project
    /// root, when no comp it places names one, when every comp it places names one, which
    /// leaves nothing to run and the project is held from its document instead, or when a node
    /// outside every comp it places names one, which no comp left out keeps from running.
    pub fn with_each_comp_naming_a_type_not_described_left_out(
        &self,
        not_described: &[NodeClassImportPath],
        why_its_node_code_did_not_describe: &str,
    ) -> Option<Self> {
        if !self.project_root {
            return None;
        }
        let not_described: HashSet<&NodeClassImportPath> = not_described.iter().collect();
        let mut nodes_kept = Vec::new();
        let mut comps_left_out = Vec::new();
        for node in &self.nodes {
            let Some(fragment) = &node.fragment else {
                if not_described.contains(&node.node_type) {
                    return None;
                }
                nodes_kept.push(node.clone());
                continue;
            };
            match the_first_node_of_a_type_not_described(&fragment.nodes, "", &not_described) {
                Some((node_path, node_type)) => comps_left_out.push(CompThatDoesNotRead {
                    comp: node.name.clone(),
                    why: format!(
                        "its node `{node_path}` is of the type `{node_type}`, which its node \
                         code did not describe: {why_its_node_code_did_not_describe}"
                    ),
                }),
                None => nodes_kept.push(node.clone()),
            }
        }
        let every_comp_is_left_out = !nodes_kept.iter().any(|node| node.fragment.is_some());
        if comps_left_out.is_empty() || every_comp_is_left_out {
            return None;
        }
        let names_left_out: HashSet<&str> = comps_left_out
            .iter()
            .map(|left_out| left_out.comp.as_str())
            .collect();
        let links_kept = self
            .links
            .iter()
            .filter(|link| {
                !names_left_out.contains(link.source.node.as_str())
                    && !names_left_out.contains(link.target.node.as_str())
            })
            .cloned()
            .collect();
        Some(Self {
            nodes: nodes_kept,
            links: links_kept,
            comps_that_do_not_read: self
                .comps_that_do_not_read
                .iter()
                .cloned()
                .chain(comps_left_out)
                .collect(),
            ..self.clone()
        })
    }
}

/// The path and type of the first of `nodes`, at any level below them, whose type is one of
/// `not_described`.
fn the_first_node_of_a_type_not_described(
    nodes: &[GraphSnapshotNode],
    path_of_names: &str,
    not_described: &HashSet<&NodeClassImportPath>,
) -> Option<(String, NodeClassImportPath)> {
    nodes.iter().find_map(|node| {
        let node_path = format!("{path_of_names}{}", node.name);
        match &node.fragment {
            Some(fragment) => the_first_node_of_a_type_not_described(
                &fragment.nodes,
                &format!("{node_path}/"),
                not_described,
            ),
            None => not_described
                .contains(&node.node_type)
                .then(|| (node_path, node.node_type.clone())),
        }
    })
}
