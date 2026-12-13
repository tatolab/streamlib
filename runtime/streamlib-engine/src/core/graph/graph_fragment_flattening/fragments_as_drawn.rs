// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The fragments of a graph as drawn: what an output of one reads, the fragment holding a
//! running node, and their render into a graph answer.

use super::*;

impl GraphFragmentsAsDrawn {
    /// What the Output `port` of the fragment whose node UUID is `fragment_node_id` reads, at
    /// any level: the port its `GraphOutput` reads, named as the graph the runtime runs names
    /// it, which is where each link out of that Output is carried from, or the Outputs it does
    /// declare. `None` when no fragment has that UUID.
    pub fn what_an_output_of_a_fragment_reads(
        &self,
        fragment_node_id: &str,
        port: &str,
    ) -> Option<Result<WhatAnOutputOfAFragmentReads>> {
        fn find_in<'drawn>(
            fragments: &'drawn [GraphFragmentAsDrawn],
            fragment_node_id: &str,
        ) -> Option<&'drawn GraphFragmentAsDrawn> {
            fragments.iter().find_map(|fragment| {
                if fragment
                    .node
                    .id
                    .is_some_and(|id| id.to_string() == fragment_node_id)
                {
                    return Some(fragment);
                }
                find_in(&fragment.fragments_it_holds, fragment_node_id)
            })
        }
        let fragment = find_in(&self.fragments, fragment_node_id)?;
        let fragment_path_of_names = fragment.path_of_names.clone();
        let outputs_it_declares: Vec<String> = fragment
            .interface_as_drawn
            .declared_ports()
            .filter(|declared| declared.direction == GraphInterfacePortDirection::Output)
            .map(|declared| declared.port.clone())
            .collect();
        let declares_it = cast_of(port).is_ok_and(|port_cast| {
            outputs_it_declares
                .iter()
                .any(|output| cast_of(output).is_ok_and(|cast| cast == port_cast))
        });
        Some(if declares_it {
            fragment
                .the_running_port_its_output_reads(port)
                .map(
                    |running_port| WhatAnOutputOfAFragmentReads::TheRunningPort {
                        fragment_path_of_names,
                        running_port,
                    },
                )
        } else {
            Ok(WhatAnOutputOfAFragmentReads::NothingItDeclares {
                fragment_path_of_names,
                outputs_it_declares,
            })
        })
    }

    /// The path of names of the fragment holding the running node whose cast name is
    /// `node_name_cast`, if a fragment holds it: a comp an open project's root places holds none
    /// of its own nodes read-only, and its nodes are edited one by one.
    pub fn fragment_holding_the_running_node(&self, node_name_cast: &str) -> Option<&str> {
        fn find_in<'drawn>(
            fragments: &'drawn [GraphFragmentAsDrawn],
            node_name_cast: &str,
        ) -> Option<&'drawn str> {
            for fragment in fragments {
                if let Some(holder) = find_in(&fragment.fragments_it_holds, node_name_cast) {
                    return Some(holder);
                }
                if fragment.placed_by_a_projects_root {
                    continue;
                }
                let mut names = HashSet::new();
                fragment.running_node_names_cast(&mut names);
                if names.contains(node_name_cast) {
                    return Some(&fragment.path_of_names);
                }
            }
            None
        }
        find_in(&self.fragments, node_name_cast)
    }

    /// The path of names of every fragment at every level, cast: names no node of the comp
    /// may take while the fragment stands.
    pub fn fragment_names_flattened_and_cast(&self) -> HashSet<String> {
        let mut names = HashSet::new();
        for fragment in &self.fragments {
            fragment.path_of_names_cast_of_it_and_each_it_holds(&mut names);
        }
        names
    }

    /// Refuse a port a fragment's interface declares, at any level, that the link rules
    /// refuse between it and the port of `graph_the_runtime_runs` linked to it.
    pub fn validate(
        &self,
        graph_the_runtime_runs: &GraphSnapshot,
        node_types: &NodeTypesOneProjectResolves,
    ) -> Result<()> {
        for fragment in &self.fragments {
            fragment.validate(graph_the_runtime_runs, node_types)?;
        }
        Ok(())
    }

    /// Render each fragment into `graph_response`, a render of the graph the runtime runs: its
    /// nodes and every link with an end on one taken out, and the fragment put back where it
    /// was drawn as one container holding them, with each drawn link to it. A comp an open
    /// project's root places holds every node running in it: the ones an edit added live among
    /// them, and none an edit took out.
    pub fn render_into(&self, graph_response: &mut GraphResponse) {
        self.render_into_knowing_the_comp_of_each_node(graph_response, &HashMap::new());
    }

    /// [`Self::render_into`], with the comp each running node runs in, by the name it runs
    /// under, as the graph holds it: a cast cut to the bound names its comp only there.
    pub fn render_into_knowing_the_comp_of_each_node(
        &self,
        graph_response: &mut GraphResponse,
        comp_of_each_node_the_graph_holds: &HashMap<String, RunningNodeOfAComp>,
    ) {
        if self.fragments.is_empty() {
            return;
        }
        let mut running_node_names_cast = HashSet::new();
        for fragment in &self.fragments {
            fragment.running_node_names_cast(&mut running_node_names_cast);
        }
        let comps_placed: HashSet<&str> = self
            .fragments
            .iter()
            .filter(|fragment| fragment.placed_by_a_projects_root)
            .map(|fragment| fragment.path_of_names.as_str())
            .collect();
        // A node of a fragment a comp holds runs in that fragment, not at the comp's own level.
        let mut running_in_a_fragment_a_comp_holds = HashSet::new();
        for comp in self
            .fragments
            .iter()
            .filter(|fragment| fragment.placed_by_a_projects_root)
        {
            for held in &comp.fragments_it_holds {
                held.running_node_names_cast(&mut running_in_a_fragment_a_comp_holds);
            }
        }
        let comp_of_each_running_node: HashMap<String, RunningNodeOfAComp> = graph_response
            .nodes
            .iter()
            .filter(|node| !running_in_a_fragment_a_comp_holds.contains(&node.name))
            .filter_map(|node| {
                comp_of_each_node_the_graph_holds
                    .get(&node.name)
                    .filter(|running| comps_placed.contains(running.comp.as_str()))
                    .cloned()
                    .or_else(|| RunningNodeOfAComp::of_the_running_name(&node.name, &comps_placed))
                    .map(|running| (node.name.clone(), running))
            })
            .collect();
        running_node_names_cast.extend(comp_of_each_running_node.keys().cloned());
        let mut running_nodes_by_cast_name = HashMap::new();
        graph_response.nodes.retain(|node| {
            if running_node_names_cast.contains(&node.name) {
                running_nodes_by_cast_name.insert(node.name.clone(), node.clone());
                return false;
            }
            true
        });
        let mut running_links = Vec::new();
        graph_response.links.retain(|link| {
            if running_node_names_cast.contains(&link.source.node)
                || running_node_names_cast.contains(&link.target.node)
            {
                running_links.push(link.clone());
                return false;
            }
            true
        });
        for fragment in &self.fragments {
            let mut container =
                fragment.rendered_as_a_container(&mut running_nodes_by_cast_name, &running_links);
            if fragment.placed_by_a_projects_root {
                fragment.render_what_its_comp_runs_now_into(
                    &mut container,
                    &mut running_nodes_by_cast_name,
                    &running_links,
                    &comp_of_each_running_node,
                );
            }
            let position = fragment
                .position_among_its_levels_nodes
                .min(graph_response.nodes.len());
            graph_response.nodes.insert(position, container);
        }
        for drawn in &self.links_touching_a_fragment {
            let position = drawn
                .position_among_the_graphs_links
                .min(graph_response.links.len());
            let running_links_it_stands_for: Vec<&LinkOutput> = drawn
                .links_it_is_carried_to
                .iter()
                .flat_map(|carried| {
                    running_links.iter().filter(move |running| {
                        ends_match(&running.source, &carried.source)
                            && ends_match(&running.target, &carried.target)
                    })
                })
                .collect();
            graph_response.links.insert(
                position,
                rendered_with_the_live_keys_of(&drawn.link, &running_links_it_stands_for),
            );
        }
        mark_each_fragment_input_a_link_feeds_as_read_from_a_wire(
            &mut graph_response.nodes,
            &graph_response.links,
        );
    }
}
