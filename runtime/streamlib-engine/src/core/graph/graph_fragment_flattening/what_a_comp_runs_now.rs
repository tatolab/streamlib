// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A placed comp rendered as what it runs now, rather than as its stored document.

use std::collections::{HashMap, HashSet};

use super::{GraphFragmentAsDrawn, RunningNodeOfAComp, cast_or_as_written, ends_match};
use crate::core::graph::cast_exposed_name_to_url_safe;
use crate::core::json_schema::{GraphNodeOutput, LinkOutput};

impl GraphFragmentAsDrawn {
    /// Bring `container`, this comp as its stored document renders it, to what its comp runs
    /// now: each running node of the comp an edit added live taken out of
    /// `running_nodes_by_cast_name` and rendered in it, each node and link an edit took out
    /// live left out, and each link between two of its running nodes an edit made live
    /// rendered in it.
    pub(super) fn render_what_its_comp_runs_now_into(
        &self,
        container: &mut GraphNodeOutput,
        running_nodes_by_cast_name: &mut HashMap<String, GraphNodeOutput>,
        running_links: &[LinkOutput],
        comp_of_each_running_node: &HashMap<String, RunningNodeOfAComp>,
    ) {
        if comp_of_each_running_node.is_empty() {
            return;
        }
        let Some(fragment) = container.fragment.as_mut() else {
            return;
        };
        let own_name_of_each_running_node: HashMap<&str, String> = comp_of_each_running_node
            .iter()
            .filter(|(_, running)| running.comp == self.path_of_names)
            .map(|(cast_name, running)| (cast_name.as_str(), cast_or_as_written(&running.own_name)))
            .collect();
        let running_own_names: HashSet<&str> = own_name_of_each_running_node
            .values()
            .map(String::as_str)
            .collect();
        let stored = self.node.fragment.clone().unwrap_or_default();
        let runs_nothing_of_its_own = |own_name: &str| {
            stored.nodes.iter().any(|node| {
                cast_or_as_written(&node.name) == own_name
                    && (node.fragment.is_some()
                        || streamlib_node_schema::is_a_node_type_of_the_graph_itself(
                            node.node_type.as_str(),
                        ))
            })
        };
        fragment.nodes.retain(|node| {
            running_own_names.contains(node.name.as_str()) || runs_nothing_of_its_own(&node.name)
        });
        let mut added_live: Vec<(&str, &String)> = own_name_of_each_running_node
            .iter()
            .filter(|(cast_name, _)| running_nodes_by_cast_name.contains_key(**cast_name))
            .map(|(cast_name, own_name)| (*cast_name, own_name))
            .collect();
        added_live.sort();
        for (cast_name, own_name) in added_live {
            if let Some(mut running) = running_nodes_by_cast_name.remove(cast_name) {
                running.name = own_name.clone();
                fragment.nodes.push(running);
            }
        }
        let own_name_of = |cast_name: &str| own_name_of_each_running_node.get(cast_name);
        let between_two_running_nodes = |link: &LinkOutput| {
            running_own_names.contains(link.source.node.as_str())
                && running_own_names.contains(link.target.node.as_str())
        };
        let running_inside: Vec<LinkOutput> = running_links
            .iter()
            .filter_map(|running| {
                let mut inside = running.clone();
                inside.source.node = own_name_of(&running.source.node)?.clone();
                inside.target.node = own_name_of(&running.target.node)?.clone();
                Some(inside)
            })
            .collect();
        let runs_as = |link: &LinkOutput, running: &LinkOutput| {
            ends_match(&running.source, &link.source) && ends_match(&running.target, &link.target)
        };
        fragment.links.retain(|link| {
            !between_two_running_nodes(link)
                || running_inside.iter().any(|running| runs_as(link, running))
        });
        for running in running_inside {
            if !fragment.links.iter().any(|link| runs_as(link, &running)) {
                fragment.links.push(running);
            }
        }
        // A fused group, a promotion and a function node's host name nodes by the cast they run
        // under; inside the comp, by their own names.
        let own_name_of_each_running_cast: HashMap<String, &String> = own_name_of_each_running_node
            .iter()
            .flat_map(|(running_name, own_name)| {
                let cast = cast_exposed_name_to_url_safe(running_name)
                    .map(|cast| cast.into_owned())
                    .ok();
                std::iter::once(((*running_name).to_owned(), own_name))
                    .chain(cast.map(|cast| (cast, own_name)))
            })
            .collect();
        let own_name_or_as_it_runs = |name: &mut String| {
            if let Some(own_name) = own_name_of_each_running_cast.get(name.as_str()) {
                *name = (*own_name).clone();
            }
        };
        for node in &mut fragment.nodes {
            if let Some(promotion) = node
                .components
                .metrics
                .as_mut()
                .and_then(|metrics| metrics.promoted_out_of_its_readers_islands.as_mut())
            {
                own_name_or_as_it_runs(&mut promotion.after_crashing_the_helper_of);
            }
            if let Some(streamlib_runtime_client_contract::local_api_wire_contract::FunctionNodeHostOnTheWire::InsideTheReadOf(readers)) =
                node.components.host.as_mut()
            {
                readers.iter_mut().for_each(own_name_or_as_it_runs);
            }
            if let Some(fused_group) = node.components.fused_group.as_mut() {
                own_name_or_as_it_runs(&mut fused_group.evaluated_by);
                fused_group
                    .members
                    .iter_mut()
                    .for_each(own_name_or_as_it_runs);
                for kernel in fused_group.kernels.iter_mut().flatten() {
                    kernel.iter_mut().for_each(own_name_or_as_it_runs);
                }
            }
        }
    }
}
