// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The links a reconcile sets aside because the engine cannot wire them now, and the live
//! links it compares the document's against.

use super::*;

impl LoadedStreamInThisRuntime {
    /// Disconnect and set aside each link of `document_links` the engine cannot wire now that
    /// the reconcile made its links, so the stream still plays: each the live graph held before
    /// it, `live_links_before`, that it took nodes and links out around, then, swept once every
    /// link is made, each from a function node into a reader that runs reactively and that only
    /// islands feed. Refused when the sweep meets one of `links_made_now`, which are judged as
    /// `connect` judges a link made now. A link carried through the function node pool is
    /// judged as the pool wires it, and left as it is.
    pub(super) fn set_aside_each_link_the_engine_cannot_wire_now(
        &self,
        document_links: &[LinkOfAGraphDocument],
        live_links_before: &HashSet<RunningLinkBetweenTwoNodesByUuid>,
        links_made_now: &HashSet<LinkUniqueId>,
    ) -> Result<()> {
        let document_link_of: HashMap<&RunningLinkBetweenTwoNodesByUuid, &LinkOfAGraphDocument> =
            document_links
                .iter()
                .map(|document_link| (&document_link.by_node_uuid, document_link))
                .collect();
        let mut drawn_link_of_each_link_held = HashMap::new();
        let mut kept_links = Vec::new();
        for live_link in self.the_live_links_by_node_uuid() {
            let [link_id] = live_link.wired_as.as_slice() else {
                continue;
            };
            let Some(document_link) = document_link_of.get(&live_link.link_as_given) else {
                continue;
            };
            drawn_link_of_each_link_held.insert(link_id.clone(), &document_link.as_drawn);
            if live_links_before.contains(&live_link.link_as_given) {
                kept_links.push(link_id.clone());
            }
        }
        let kept_links_the_engine_cannot_wire = self.compiler.scope_reading(|graph| {
            let mut kept_links_the_engine_cannot_wire = Vec::new();
            for link_id in kept_links {
                if let Err(why_the_engine_cannot_wire_it) =
                    refuse_a_held_link_the_engine_cannot_wire(graph, link_in(graph, &link_id)?)
                {
                    kept_links_the_engine_cannot_wire
                        .push((link_id, why_the_engine_cannot_wire_it));
                }
            }
            Ok::<_, Error>(kept_links_the_engine_cannot_wire)
        })?;
        let links_set_aside = self.set_aside_each_link_the_engine_cannot_wire(
            kept_links_the_engine_cannot_wire,
            links_made_now,
            |link_id| {
                drawn_link_of_each_link_held
                    .get(link_id)
                    .map(|link| (*link).clone())
            },
        )?;
        self.graph_only_nodes_as_drawn
            .lock()
            .links_set_aside
            .extend(links_set_aside);
        Ok(())
    }

    /// Set aside each of `links_the_engine_cannot_wire`, beside why the engine cannot wire it,
    /// then each link from a function node into a reader that runs reactively and that only
    /// islands feed, swept once every link is made, so the order they are made in never
    /// matters: disconnected within the graph edits held for one commit, and answered as
    /// drawn, as `drawn_link_of` answers it, among the links to draw set aside. Refused when
    /// the sweep meets one of `links_made_now`, which are judged as `connect` judges a link
    /// made now.
    pub(in crate::core::runtime) fn set_aside_each_link_the_engine_cannot_wire(
        &self,
        links_the_engine_cannot_wire: Vec<(LinkUniqueId, Error)>,
        links_made_now: &HashSet<LinkUniqueId>,
        drawn_link_of: impl Fn(&LinkUniqueId) -> Option<GraphSnapshotLink>,
    ) -> Result<Vec<LinkSetAside>> {
        let mut island_links_the_engine_cannot_wire: Vec<(LinkUniqueId, Error)> =
            self.compiler.scope_reading(|graph| {
                the_island_links_into_a_reactive_reader_only_islands_feed(graph).collect()
            });
        if let Some(made_now) = island_links_the_engine_cannot_wire
            .iter()
            .position(|(link_id, _)| links_made_now.contains(link_id))
        {
            return Err(island_links_the_engine_cannot_wire.swap_remove(made_now).1);
        }
        let mut links_set_aside = Vec::new();
        for (link_id, why_the_engine_cannot_wire_it) in links_the_engine_cannot_wire
            .into_iter()
            .chain(island_links_the_engine_cannot_wire)
        {
            let drawn_link = drawn_link_of(&link_id);
            self.disconnect_within_the_graph_edits_held(&link_id)?;
            if let Some(link) = drawn_link {
                links_set_aside.push(LinkSetAside::because_of(
                    link,
                    &why_the_engine_cannot_wire_it,
                ));
            }
        }
        Ok(links_set_aside)
    }

    /// Each node the live graph holds as it was given, as a reconcile compares it.
    pub(in crate::core::runtime) fn the_live_nodes(&self) -> Vec<LiveNodeAsTheGraphHoldsIt> {
        self.compiler
            .scope(|this_streams_graph, _tx| the_live_nodes_as_given_of(this_streams_graph))
    }

    /// Each link this stream's graph holds set aside, by its validation or as one the engine
    /// cannot wire, each end its node's UUID; one naming a node the graph no longer holds is
    /// left out.
    pub(in crate::core::runtime) fn the_links_set_aside_by_node_uuid(
        &self,
    ) -> HashSet<RunningLinkBetweenTwoNodesByUuid> {
        let by_node_uuid = self.the_link_set_aside_by_node_uuid();
        self.graph_only_nodes_as_drawn
            .lock()
            .links_set_aside
            .iter()
            .filter_map(by_node_uuid)
            .collect()
    }

    /// Take `link`, each end its node's UUID, off the links this stream's graph holds set
    /// aside; whether it held it set aside.
    pub(in crate::core::runtime) fn forget_the_link_set_aside(
        &self,
        link: &RunningLinkBetweenTwoNodesByUuid,
    ) -> bool {
        let by_node_uuid = self.the_link_set_aside_by_node_uuid();
        let mut drawn = self.graph_only_nodes_as_drawn.lock();
        let held_before = drawn.links_set_aside.len();
        drawn
            .links_set_aside
            .retain(|set_aside| by_node_uuid(set_aside).as_ref() != Some(link));
        drawn.links_set_aside.len() != held_before
    }

    /// A link set aside, each end its node's UUID; `None` when it names a node the graph no
    /// longer holds.
    pub(super) fn the_link_set_aside_by_node_uuid(
        &self,
    ) -> impl Fn(&LinkSetAside) -> Option<RunningLinkBetweenTwoNodesByUuid> {
        let node_uuid_of_each_name: HashMap<String, Uuid> = self
            .the_live_nodes()
            .into_iter()
            .map(|live_node| (live_node.display_name, live_node.node_uuid))
            .collect();
        move |set_aside| {
            let node_uuid_named = |node_name: &str| {
                cast_name(node_name)
                    .ok()
                    .and_then(|cast| node_uuid_of_each_name.get(&cast).copied())
            };
            RunningLinkBetweenTwoNodesByUuid::of_drawn_link(
                (
                    node_uuid_named(&set_aside.link.source.node)?,
                    &set_aside.link.source.port,
                    set_aside.link.source.member.as_deref(),
                ),
                (
                    node_uuid_named(&set_aside.link.target.node)?,
                    &set_aside.link.target.port,
                    set_aside.link.target.member.as_deref(),
                ),
            )
            .ok()
        }
    }

    /// Each link the live graph holds as it was given, by node UUID.
    pub(super) fn the_live_links_as_given(&self) -> HashSet<RunningLinkBetweenTwoNodesByUuid> {
        self.the_live_links_by_node_uuid()
            .into_iter()
            .map(|live_link| live_link.link_as_given)
            .collect()
    }

    /// Each link the live graph holds that `connect` would refuse made now, by its pin types,
    /// its Image formats or anything else, beside what its ends are judged by.
    pub(super) fn the_live_links_connect_refuses(
        &self,
    ) -> HashMap<RunningLinkBetweenTwoNodesByUuid, TheEndsALinkIsJudgedBy> {
        let live_links = self.the_live_links_as_given();
        self.compiler.scope_reading(|graph| {
            let node_run_id_of_each_node_uuid: HashMap<Uuid, NodeRunId> = graph
                .traversal()
                .v(())
                .iter()
                .map(|node| (node.node_uuid, node.id.clone()))
                .collect();
            live_links
                .into_iter()
                .filter_map(|link| {
                    let from = OutputLinkPortRef::new(
                        node_run_id_of_each_node_uuid
                            .get(&link.source_node)?
                            .clone(),
                        &link.source_port,
                    )
                    .at_member(link.source_member.clone());
                    let to = InputLinkPortRef::new(
                        node_run_id_of_each_node_uuid
                            .get(&link.target_node)?
                            .clone(),
                        &link.target_port,
                    )
                    .at_member(link.target_member.clone());
                    if !a_link_made_now_would_be_refused(graph, &from, &to) {
                        return None;
                    }
                    let ends = the_ends_a_link_is_judged_by(graph, &from, &to)?;
                    Some((link, ends))
                })
                .collect()
        })
    }

    /// Each link the live graph holds as it was given, by node UUID, beside the links it is
    /// wired as, as a reconcile compares it.
    pub(in crate::core::runtime) fn the_live_links_by_node_uuid(&self) -> Vec<LiveLinkAsGiven> {
        self.compiler.scope(|this_streams_graph, _tx| {
            the_live_links_as_given_by_node_uuid_of(this_streams_graph)
        })
    }
}
