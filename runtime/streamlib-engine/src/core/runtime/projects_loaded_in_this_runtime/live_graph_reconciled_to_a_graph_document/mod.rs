// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use serde_json::{Map, Value};
use streamlib_project_repository::{COMP_DOCUMENT_ASSET_KEY, CompDocumentsAnEditStaged};
use uuid::Uuid;

use crate::core::compiler::compiler_ops::function_node_island::{
    link_in, the_island_links_into_a_reactive_reader_only_islands_feed,
};
use crate::core::compiler::compiler_ops::function_node_pool::the_links_carried_through_the_function_node_pool_of;
use crate::core::descriptors::NodeClassImportPath;
use crate::core::graph::display_view_of_a_viewer::{
    is_a_link_of_a_display_view_of_a_viewer, is_a_node_type_the_runtime_runs_for_itself,
};
use crate::core::graph::graph_snapshot::{
    GraphSnapshot, GraphSnapshotLink, GraphSnapshotNode, GraphSnapshotWithGraphOnlyNodesResolved,
    LinkSetAside,
};
use crate::core::graph::{
    ALinkConnected, Graph, GraphNodeWithComponents, LinkUniqueId, NodeRunId, StateComponent,
    TheEndsALinkIsJudgedBy, a_link_made_now_would_be_refused, cast_exposed_name_to_url_safe,
    the_ends_a_link_is_judged_by,
};
use crate::core::logging::carrying_this_threads_project_log_route_entry;
use crate::core::nodes::NodeSpec;
use crate::core::runtime::LoadedProjectInThisRuntime;
use crate::core::runtime::operations_runtime::{
    ALinkConnectedOrSetAside, ConfigReferencesOfTheAddedNode, GraphEditsHeldForOneCommit,
    WhenTheEngineCannotWireALink, add_node_impl, connect_impl,
    describe_the_type_an_add_names_when_it_must, disconnect_impl,
    refuse_a_held_link_the_engine_cannot_wire, remove_node_impl,
};
use crate::core::runtime::projects_loaded_in_this_runtime::loaded_project::{
    SavedValuesOfAKeptNode, set_the_saved_values_of_each_kept_node_and_hand_them_over,
};
use crate::core::{Error, InputLinkPortRef, OutputLinkPortRef, Result};

/// One link of a running graph, each end its node's UUID and its port's cast name.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(in crate::core::runtime) struct RunningLinkBetweenTwoNodesByUuid {
    pub(in crate::core::runtime) source_node: Uuid,
    pub(in crate::core::runtime) source_port: String,
    pub(in crate::core::runtime) source_member: Option<String>,
    pub(in crate::core::runtime) target_node: Uuid,
    pub(in crate::core::runtime) target_port: String,
    pub(in crate::core::runtime) target_member: Option<String>,
}

impl RunningLinkBetweenTwoNodesByUuid {
    /// The link from `source_port` of `source_node`, or its member `source_member`, to
    /// `target_port` of `target_node`, or its member `target_member`, each port as drawn, under
    /// its cast name; refused when a name does not cast.
    pub(in crate::core::runtime) fn of_drawn_link(
        (source_node, source_port, source_member): (Uuid, &str, Option<&str>),
        (target_node, target_port, target_member): (Uuid, &str, Option<&str>),
    ) -> Result<Self> {
        Ok(Self {
            source_node,
            source_port: cast_name(source_port)?,
            source_member: source_member.map(str::to_owned),
            target_node,
            target_port: cast_name(target_port)?,
            target_member: target_member.map(str::to_owned),
        })
    }
}

/// One link the live graph holds as it was given, as a reconcile compares it to the document's,
/// beside the links it is wired as, which a disconnect of it takes out together.
pub(in crate::core::runtime) struct LiveLinkAsGiven {
    pub(in crate::core::runtime) link_as_given: RunningLinkBetweenTwoNodesByUuid,
    pub(in crate::core::runtime) wired_as: Vec<LinkUniqueId>,
}

/// Which links a reconcile makes as a saved graph's, keeping one its pin types or Image formats
/// alone refuse when both its ends travel as one kind of message, and which it judges as `connect`
/// judges a link made now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::core::runtime) enum LinksAReconcileMakes {
    /// Each link, the document being a saved graph: read from disk, or as the comp drew it.
    EachAsASavedGraphsLink,
    /// A link the live graph held when the reconcile began though `connect` would refuse it made
    /// now, a saved graph's link the reconcile remakes, as a saved graph's while its two ends are
    /// judged by what they were then; any other as one an edit makes now.
    ThoseTheLiveGraphKeptThoughConnectRefusesThem,
}

/// What drew the document a reconcile brings the live graph to, which sets the node types it
/// describes in the project's interpreter and what it does with a link it keeps that the engine
/// cannot wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WhatDrewTheDocumentAReconcileTakes {
    /// A saved graph, read from disk or as the comp drew it: every type it names is described
    /// anew, as a load does, and a kept link the engine cannot wire is set aside so the project
    /// still plays.
    ASavedGraph,
    /// A graph edit: only a type the comp does not resolve yet is described, and a kept link
    /// the engine cannot wire refuses the edit, as a live add and a live removal do.
    AGraphEdit,
}

impl LinksAReconcileMakes {
    /// How a reconcile making `link`, whose two ends are now judged by `ends_now`, judges it,
    /// `kept_though_connect_refuses_them` holding what the ends of each link the live graph held
    /// so when it began were judged by.
    fn for_a_link(
        self,
        link: &RunningLinkBetweenTwoNodesByUuid,
        ends_now: Option<&TheEndsALinkIsJudgedBy>,
        kept_though_connect_refuses_them: &HashMap<
            RunningLinkBetweenTwoNodesByUuid,
            TheEndsALinkIsJudgedBy,
        >,
    ) -> ALinkConnected {
        match self {
            Self::EachAsASavedGraphsLink => ALinkConnected::OfASavedGraph,
            Self::ThoseTheLiveGraphKeptThoughConnectRefusesThem
                if ends_now.is_some() && kept_though_connect_refuses_them.get(link) == ends_now =>
            {
                ALinkConnected::OfASavedGraph
            }
            Self::ThoseTheLiveGraphKeptThoughConnectRefusesThem => ALinkConnected::MadeNow,
        }
    }
}

/// One node the live graph holds, as a reconcile compares it to the document's.
pub(in crate::core::runtime) struct LiveNodeAsTheGraphHoldsIt {
    pub(in crate::core::runtime) node_run_id: NodeRunId,
    pub(in crate::core::runtime) node_uuid: Uuid,
    pub(in crate::core::runtime) display_name: String,
    pub(in crate::core::runtime) node_type: NodeClassImportPath,
    pub(in crate::core::runtime) input_values: Map<String, Value>,
    pub(in crate::core::runtime) studio: Map<String, Value>,
}

/// A graph document a reconcile accepted: resolved and validated, each node's index in the graph
/// the runtime runs by its UUID, its links, and each link the project held set aside before it.
struct GraphDocumentAcceptedForAReconcile {
    resolution: GraphSnapshotWithGraphOnlyNodesResolved,
    document_node_index_by_uuid: HashMap<Uuid, usize>,
    document_links: Vec<LinkOfAGraphDocument>,
    links_set_aside_before_the_document: HashSet<RunningLinkBetweenTwoNodesByUuid>,
}

/// One link of a graph document, by node UUID and as the document draws it.
struct LinkOfAGraphDocument {
    by_node_uuid: RunningLinkBetweenTwoNodesByUuid,
    as_drawn: GraphSnapshotLink,
}

/// The name a kept node holds between the two passes of a reconcile's renames while another
/// kept node takes its name, unique by its UUID, so two nodes that swap names never meet.
fn a_name_no_document_node_holds_while_renames_swap(node_uuid: Uuid) -> String {
    format!("renaming-{node_uuid}")
}

fn cast_name(name: &str) -> Result<String> {
    Ok(cast_exposed_name_to_url_safe(name)?.into_owned())
}

impl LoadedProjectInThisRuntime {
    /// Bring this comp's live graph to the graph `graph_document` holds, each node matched by its
    /// UUID: a node the document no longer holds, or holds as another type, taken out; a kept node
    /// renamed, reconfigured and repinned to the document's; each new node added; and the links
    /// made to be the document's. The document is resolved and validated whole, as a load is,
    /// before the live graph is touched. A kept node not handed the values the document sets on it
    /// fails the reconcile once every node and link is made. Each link it makes as a saved graph's,
    /// as `links_it_makes` says, is kept when its pin types or Image formats alone refuse it and
    /// both its ends travel as one kind of message, and is set aside, not made, when the engine
    /// cannot wire it; so is a link the comp held set aside before, and a link the live graph
    /// keeps that the engine cannot wire once the reconcile made its links. Each comp fragment placing a comp `comp_documents_an_edit_staged` holds places it as the
    /// edit staged it rather than as its document is on disk.
    pub(in crate::core::runtime) async fn reconcile_the_live_graph_to_the_graph_document(
        &self,
        graph_document: Value,
        links_it_makes: LinksAReconcileMakes,
        comp_documents_an_edit_staged: &CompDocumentsAnEditStaged,
    ) -> Result<()> {
        self.in_one_commit(self.reconcile_the_live_graph_within_the_graph_edits_held(
            graph_document,
            links_it_makes,
            comp_documents_an_edit_staged,
            WhatDrewTheDocumentAReconcileTakes::ASavedGraph,
            &BTreeSet::new(),
        ))
        .await
    }

    /// Bring this comp's live graph to `graph_document`, the document a graph edit drew, as
    /// [`Self::reconcile_the_live_graph_to_the_graph_document`] does, as
    /// [`WhatDrewTheDocumentAReconcileTakes::AGraphEdit`] says.
    pub(in crate::core::runtime) async fn reconcile_the_live_graph_to_the_graph_document_an_edit_drew(
        &self,
        graph_document: Value,
        links_it_makes: LinksAReconcileMakes,
        comp_documents_an_edit_staged: &CompDocumentsAnEditStaged,
    ) -> Result<()> {
        self.in_one_commit(self.reconcile_the_live_graph_within_the_graph_edits_held(
            graph_document,
            links_it_makes,
            comp_documents_an_edit_staged,
            WhatDrewTheDocumentAReconcileTakes::AGraphEdit,
            &BTreeSet::new(),
        ))
        .await
    }

    /// Bring this comp's live graph to the graph `graph_document` holds, from synchronous
    /// code, as [`Self::reconcile_the_live_graph_to_the_graph_document`] does.
    pub(in crate::core::runtime) fn reconcile_the_live_graph_to_the_graph_document_from_synchronous_code(
        self: &Arc<Self>,
        graph_document: serde_json::Value,
        links_it_makes: LinksAReconcileMakes,
    ) -> Result<()> {
        let project = Arc::clone(self);
        self.block_on_the_engines_tokio_runtime(async move {
            project
                .reconcile_the_live_graph_to_the_graph_document(
                    graph_document,
                    links_it_makes,
                    &CompDocumentsAnEditStaged::default(),
                )
                .await
        })
    }

    /// Bring this comp's live graph to the graph `graph_document` holds, a saved graph read from
    /// disk, from synchronous code, as [`Self::reconcile_the_live_graph_to_the_graph_document`]
    /// does, each node of a type one of `modules_whose_code_changed` declares replaced by one
    /// made from the module's code now, in the same commit.
    pub(in crate::core::runtime) fn reconcile_the_live_graph_replacing_each_node_of_the_modules_from_synchronous_code(
        self: &Arc<Self>,
        graph_document: serde_json::Value,
        modules_whose_code_changed: BTreeSet<String>,
    ) -> Result<()> {
        let project = Arc::clone(self);
        self.block_on_the_engines_tokio_runtime(async move {
            project
                .in_one_commit(
                    project.reconcile_the_live_graph_within_the_graph_edits_held(
                        graph_document,
                        LinksAReconcileMakes::EachAsASavedGraphsLink,
                        &CompDocumentsAnEditStaged::default(),
                        WhatDrewTheDocumentAReconcileTakes::ASavedGraph,
                        &modules_whose_code_changed,
                    ),
                )
                .await
        })
    }

    /// Reconcile the live graph to `graph_document` within the graph edits the running task
    /// holds for one commit, each node of a type one of `modules_whose_code_changed` declares
    /// made anew.
    async fn reconcile_the_live_graph_within_the_graph_edits_held(
        &self,
        mut graph_document: Value,
        links_it_makes: LinksAReconcileMakes,
        comp_documents_an_edit_staged: &CompDocumentsAnEditStaged,
        what_drew_the_document: WhatDrewTheDocumentAReconcileTakes,
        modules_whose_code_changed: &BTreeSet<String>,
    ) -> Result<()> {
        if let Value::Object(document) = &mut graph_document {
            let comp_asset = self.project_location().comp_asset;
            document
                .entry(COMP_DOCUMENT_ASSET_KEY)
                .or_insert_with(|| Value::String(comp_asset.to_string()));
        }
        let graph_document = streamlib_project_repository::graph_document_as_its_project_reads_it(
            self.project_directory(),
            &graph_document,
            comp_documents_an_edit_staged,
        )
        .map_err(Error::GraphError)?;
        let graph_whose_every_node_holds_a_uuid =
            GraphSnapshot::from_graph_document(graph_document)?
                .with_a_uuid_minted_for_each_node_holding_none();
        let node_types_the_document_names =
            graph_whose_every_node_holds_a_uuid.node_types_its_running_nodes_name_at_every_level();
        let described_node_types_before_the_document = self
            .node_types_this_project_resolves()
            .the_described_node_types_as_they_stand_now(node_types_the_document_names.iter())?;
        let accepted = match self
            .the_graph_document_described_resolved_and_validated(
                graph_whose_every_node_holds_a_uuid,
                node_types_the_document_names,
                what_drew_the_document,
            )
            .await
        {
            Ok(accepted) => accepted,
            Err(refusal) => {
                self.node_types_this_project_resolves()
                    .put_back_the_described_node_types_as_they_stood(
                        described_node_types_before_the_document,
                    );
                return Err(refusal);
            }
        };
        let GraphDocumentAcceptedForAReconcile {
            resolution,
            document_node_index_by_uuid,
            document_links,
            links_set_aside_before_the_document,
        } = accepted;
        let graph = &resolution.graph_the_runtime_runs;
        let document_node_by_uuid: HashMap<Uuid, &GraphSnapshotNode> = document_node_index_by_uuid
            .into_iter()
            .map(|(node_uuid, node_index)| (node_uuid, &graph.nodes[node_index]))
            .collect();
        let document_link_set: HashSet<&RunningLinkBetweenTwoNodesByUuid> = document_links
            .iter()
            .map(|document_link| &document_link.by_node_uuid)
            .collect();
        let kept_though_connect_refuses_them = match links_it_makes {
            LinksAReconcileMakes::EachAsASavedGraphsLink => HashMap::new(),
            LinksAReconcileMakes::ThoseTheLiveGraphKeptThoughConnectRefusesThem => {
                self.the_live_links_connect_refuses()
            }
        };

        // Whether the reconcile changes the live graph, which a graph edit's reconcile that
        // changes nothing announces no change of.
        let mut it_changes_the_live_graph = false;
        for live_node in self.the_live_nodes() {
            let kept = document_node_by_uuid
                .get(&live_node.node_uuid)
                .is_some_and(|document_node| document_node.node_type == live_node.node_type)
                && !is_declared_by_one_of(&live_node.node_type, modules_whose_code_changed);
            if !kept {
                it_changes_the_live_graph = true;
                remove_node_impl(self.live_graph_change(), live_node.node_run_id).await?;
            }
        }
        for live_link in self.the_live_links_by_node_uuid() {
            if document_link_set.contains(&live_link.link_as_given) {
                continue;
            }
            for link_id in live_link.wired_as {
                it_changes_the_live_graph = true;
                disconnect_impl(self.live_graph_change(), link_id).await?;
            }
        }

        let node_names_the_graph_only_nodes_hold =
            resolution.graph_only_nodes_as_drawn.node_names_cast();
        let comps_the_project_places = resolution
            .graph_only_nodes_as_drawn
            .fragments_as_drawn
            .the_comps_a_projects_root_places();
        let comps_that_do_not_read = resolution
            .graph_the_runtime_runs
            .comps_that_do_not_read
            .clone();
        let graphics_frames_in_flight = resolution.graph_the_runtime_runs.graphics_frames_in_flight;
        self.compiler.scope(|this_comps_graph, _tx| {
            this_comps_graph
                .set_node_names_the_graph_only_nodes_hold(node_names_the_graph_only_nodes_hold);
            this_comps_graph.set_comps_the_project_places(comps_the_project_places);
            this_comps_graph.set_comps_that_do_not_read(comps_that_do_not_read);
            this_comps_graph.set_graphics_frames_in_flight(graphics_frames_in_flight);
        });
        if let Some(context) = self.runtime_context_while_started() {
            context
                .gpu
                .graphics_frames_in_flight_budget()
                .let_each_node_have_in_flight(graphics_frames_in_flight);
        }
        *self.graph_only_nodes_as_drawn.lock() = resolution.graph_only_nodes_as_drawn;

        let kept_live_nodes = self.the_live_nodes();
        let mut kept_live_nodes_to_rename = Vec::new();
        let mut kept_nodes_whose_saved_values_change = Vec::new();
        for live_node in &kept_live_nodes {
            let document_node = document_node_by_uuid[&live_node.node_uuid];
            if live_node.display_name != cast_name(&document_node.name)? {
                kept_live_nodes_to_rename.push((live_node, document_node));
            }
        }
        let held = GraphEditsHeldForOneCommit::the_ones_this_task_holds();
        self.compiler.scope(|this_comps_graph, _tx| -> Result<()> {
            let names_the_renamed_nodes_take = kept_live_nodes_to_rename
                .iter()
                .map(|(_, document_node)| cast_name(&document_node.name))
                .collect::<Result<HashSet<String>>>()?;
            let mut name_each_node_holds: HashMap<NodeRunId, String> = kept_live_nodes_to_rename
                .iter()
                .map(|(live_node, _)| {
                    (
                        live_node.node_run_id.clone(),
                        live_node.display_name.clone(),
                    )
                })
                .collect();
            let mut rename = |node_run_id: &NodeRunId, name: &str| -> Result<()> {
                let renamed = this_comps_graph
                    .traversal_mut()
                    .rename_v(node_run_id, name)?;
                if let Some(name_before) = name_each_node_holds.insert(node_run_id.clone(), renamed)
                    && let Some(held) = &held
                {
                    held.hold_the_name_before_a_rename(node_run_id, name_before);
                }
                Ok(())
            };
            for (live_node, _) in &kept_live_nodes_to_rename {
                if !names_the_renamed_nodes_take.contains(&live_node.display_name) {
                    continue;
                }
                rename(
                    &live_node.node_run_id,
                    &a_name_no_document_node_holds_while_renames_swap(live_node.node_uuid),
                )?;
            }
            for (live_node, document_node) in &kept_live_nodes_to_rename {
                rename(&live_node.node_run_id, &document_node.name)?;
            }
            Ok(())
        })?;
        let node_types = self.node_types_this_project_resolves();
        let kept_node_uuids: HashSet<Uuid> = kept_live_nodes
            .iter()
            .map(|live_node| live_node.node_uuid)
            .collect();
        for document_node in &graph.nodes {
            let Some(node_uuid) = document_node.id.filter(|id| !kept_node_uuids.contains(id))
            else {
                continue;
            };
            it_changes_the_live_graph = true;
            describe_the_type_an_add_names_when_it_must(
                &self.node_interpreter_launch_record,
                &document_node.node_type,
                self.lend_directory(),
                ConfigReferencesOfTheAddedNode::ValidatedWithTheWholeGraphBeforeTheAdd,
            )
            .await?;
            let spec = NodeSpec::of_the_type(document_node.node_type.clone())
                .with_input_values_and_studio_fields(
                    document_node.input_values.clone(),
                    document_node.studio.clone(),
                )
                .with_display_name(document_node.name.clone())
                .with_node_uuid(node_uuid);
            add_node_impl(
                self.live_graph_change(),
                Arc::clone(&self.node_interpreter_launch_record),
                self.lend_directory(),
                spec,
                ConfigReferencesOfTheAddedNode::ValidatedWithTheWholeGraphBeforeTheAdd,
            )
            .await?;
        }
        for live_node in &kept_live_nodes {
            let document_node = document_node_by_uuid[&live_node.node_uuid];
            let document_input_values = document_node.input_values.clone();
            let ports_of_a_view = node_types
                .is_a_view_type_of_this_comps_project(&live_node.node_type)
                .then(|| node_types.port_info(&live_node.node_type))
                .flatten();
            let document_input_values = match ports_of_a_view {
                Some(ports) => {
                    crate::core::nodes::the_saved_values_without_any_on_an_output_a_panel_writes(
                        node_types,
                        &live_node.node_type,
                        &ports,
                        &live_node.display_name,
                        document_input_values,
                    )
                }
                None => document_input_values,
            };
            if live_node.input_values != document_input_values
                || live_node.studio != document_node.studio
            {
                kept_nodes_whose_saved_values_change.push(SavedValuesOfAKeptNode {
                    node_run_id: live_node.node_run_id.clone(),
                    input_values: document_input_values,
                    studio: document_node.studio.clone(),
                });
            }
        }
        let it_changes_the_kept_nodes = !kept_live_nodes_to_rename.is_empty()
            || !kept_nodes_whose_saved_values_change.is_empty();
        let nodes_whose_saved_values_change: Vec<NodeRunId> = kept_nodes_whose_saved_values_change
            .iter()
            .map(|kept_node| kept_node.node_run_id.clone())
            .collect();
        let saved_values_handed_over = self.with_no_other_input_value_change(|| {
            set_the_saved_values_of_each_kept_node_and_hand_them_over(
                self.compiler.graph_lock(),
                kept_nodes_whose_saved_values_change,
            )
        });
        for node_run_id in &nodes_whose_saved_values_change {
            self.judge_again_the_links_the_type_choices_of_the_node_reach(node_run_id);
        }
        self.make_anew_each_failed_node_of(&kept_live_nodes);

        let node_run_id_of_each_node_uuid: HashMap<Uuid, NodeRunId> = self
            .the_live_nodes()
            .into_iter()
            .map(|live_node| (live_node.node_uuid, live_node.node_run_id))
            .collect();
        let live_links = self.the_live_links_as_given();
        let node_of = |node_uuid: &Uuid| {
            node_run_id_of_each_node_uuid
                .get(node_uuid)
                .cloned()
                .ok_or_else(|| {
                    Error::GraphError(format!("the live graph holds no node {node_uuid}"))
                })
        };
        let mut links_made_now = HashSet::new();
        for LinkOfAGraphDocument {
            by_node_uuid: document_link,
            as_drawn,
        } in &document_links
        {
            if live_links.contains(document_link) {
                continue;
            }
            it_changes_the_live_graph = true;
            let from = OutputLinkPortRef::new(
                node_of(&document_link.source_node)?,
                &document_link.source_port,
            )
            .at_member(document_link.source_member.clone());
            let to = InputLinkPortRef::new(
                node_of(&document_link.target_node)?,
                &document_link.target_port,
            )
            .at_member(document_link.target_member.clone());
            let ends_now = self
                .compiler
                .scope_reading(|graph| the_ends_a_link_is_judged_by(graph, &from, &to));
            let a_link_connected = links_it_makes.for_a_link(
                document_link,
                ends_now.as_ref(),
                &kept_though_connect_refuses_them,
            );
            let when_the_engine_cannot_wire_it = if a_link_connected
                == ALinkConnected::OfASavedGraph
                || links_set_aside_before_the_document.contains(document_link)
            {
                WhenTheEngineCannotWireALink::SetAsideLeavingTheReaderRuleToASweep
            } else {
                WhenTheEngineCannotWireALink::RefuseLeavingTheReaderRuleToASweep
            };
            match connect_impl(
                self.live_graph_change(),
                from,
                to,
                a_link_connected,
                when_the_engine_cannot_wire_it,
            )
            .await?
            {
                ALinkConnectedOrSetAside::Connected(link_id) => {
                    if when_the_engine_cannot_wire_it
                        == WhenTheEngineCannotWireALink::RefuseLeavingTheReaderRuleToASweep
                    {
                        links_made_now.insert(link_id);
                    }
                }
                ALinkConnectedOrSetAside::SetAside(why_the_engine_cannot_wire_it) => {
                    self.graph_only_nodes_as_drawn.lock().links_set_aside.push(
                        LinkSetAside::because_of(as_drawn.clone(), &why_the_engine_cannot_wire_it),
                    );
                }
            }
        }
        // A graph edit that leaves a reader fed only by islands is refused, as a live removal
        // is, rather than played on with the island's link set aside.
        if what_drew_the_document == WhatDrewTheDocumentAReconcileTakes::AGraphEdit {
            links_made_now.extend(
                self.the_live_links_by_node_uuid()
                    .into_iter()
                    .flat_map(|live_link| live_link.wired_as),
            );
        }
        let links_set_aside_before = self.graph_only_nodes_as_drawn.lock().links_set_aside.len();
        self.set_aside_each_link_the_engine_cannot_wire_now(
            &document_links,
            &live_links,
            &links_made_now,
        )?;
        it_changes_the_live_graph |= it_changes_the_kept_nodes
            || self.graph_only_nodes_as_drawn.lock().links_set_aside.len()
                != links_set_aside_before;
        if it_changes_the_live_graph
            || what_drew_the_document == WhatDrewTheDocumentAReconcileTakes::ASavedGraph
        {
            self.announce_the_graph_changed();
        }
        saved_values_handed_over
    }

    /// Log that the next commit makes each of `kept_live_nodes` that is failed for a cause an
    /// edit makes anew anew in place, so a reload that keeps a failed node tries it again from
    /// what the document and the node code hold now.
    fn make_anew_each_failed_node_of(&self, kept_live_nodes: &[LiveNodeAsTheGraphHoldsIt]) {
        let failed: Vec<NodeRunId> = self.compiler.scope_reading(|graph| {
            kept_live_nodes
                .iter()
                .filter(|live_node| {
                    graph
                        .traversal()
                        .v(&live_node.node_run_id)
                        .first()
                        .and_then(|node| node.get::<StateComponent>())
                        .is_some_and(|state| {
                            state
                                .clone_inner()
                                .is_failed_for_a_cause_an_edit_makes_anew()
                        })
                })
                .map(|live_node| live_node.node_run_id.clone())
                .collect()
        });
        if !failed.is_empty() {
            self.compiler
                .log_that_each_failed_node_is_made_anew(&failed);
        }
    }

    /// Describe each type `graph_whose_every_node_holds_a_uuid` names into this comp, as
    /// `what_drew_the_document` says, then
    /// resolve its graph-only nodes and validate it, as a load does, touching no live node.
    async fn the_graph_document_described_resolved_and_validated(
        &self,
        mut graph_whose_every_node_holds_a_uuid: GraphSnapshot,
        mut node_types_the_document_names: Vec<NodeClassImportPath>,
        what_drew_the_document: WhatDrewTheDocumentAReconcileTakes,
    ) -> Result<GraphDocumentAcceptedForAReconcile> {
        if what_drew_the_document == WhatDrewTheDocumentAReconcileTakes::AGraphEdit {
            node_types_the_document_names.retain(|node_type| {
                self.node_types_this_project_resolves()
                    .descriptor(node_type)
                    .is_none()
            });
        }
        if let Some(why_none_of_its_node_code_is_read) = self
            .node_types_this_project_resolves()
            .why_every_node_type_is_held_as_a_placeholder()
        {
            self.node_types_this_project_resolves()
                .hold_a_placeholder_of_each_node_type_not_described(
                    &graph_whose_every_node_holds_a_uuid,
                    &why_none_of_its_node_code_is_read,
                );
        } else {
            let launch_record = Arc::clone(&self.node_interpreter_launch_record);
            let lend_directory = self.lend_directory();
            let described = tokio::task::spawn_blocking(
                carrying_this_threads_project_log_route_entry(move || {
                    launch_record.describe_and_register_every_type_a_load_names(
                        node_types_the_document_names.iter(),
                        lend_directory.as_deref(),
                    )
                }),
            )
            .await
            .map_err(|join_failure| {
                Error::Runtime(format!(
                    "the describe of the graph's node types did not finish: {join_failure}"
                ))
            })?;
            match described {
                Ok(()) => {}
                // A graph edit naming a type its node code does not describe is refused; a
                // document read again leaves out each comp naming one, so the rest runs.
                Err(Error::NodeTypesNotDescribed {
                    node_types,
                    refusal,
                }) if what_drew_the_document != WhatDrewTheDocumentAReconcileTakes::AGraphEdit => {
                    graph_whose_every_node_holds_a_uuid = graph_whose_every_node_holds_a_uuid
                        .with_each_comp_naming_a_type_not_described_left_out(&node_types, &refusal)
                        .ok_or(Error::NodeTypesNotDescribed {
                            node_types,
                            refusal,
                        })?;
                }
                Err(refusal) => return Err(refusal),
            }
        }
        let resolution = graph_whose_every_node_holds_a_uuid
            .with_graph_only_nodes_resolved(self.node_types_this_project_resolves())?
            .validated_setting_aside_each_link_it_refuses(
                self.node_types_this_project_resolves(),
            )?;
        let graph = &resolution.graph_the_runtime_runs;

        let mut document_node_index_by_uuid: HashMap<Uuid, usize> = HashMap::new();
        let mut document_node_uuid_by_name_cast: HashMap<String, Uuid> = HashMap::new();
        for (node_index, node) in graph.nodes.iter().enumerate() {
            let node_uuid = node
                .id
                .ok_or_else(|| Error::GraphError(format!("node `{}` holds no UUID", node.name)))?;
            document_node_index_by_uuid.insert(node_uuid, node_index);
            document_node_uuid_by_name_cast.insert(cast_name(&node.name)?, node_uuid);
        }
        let document_node_uuid_named = |node_name: &str| -> Result<Uuid> {
            document_node_uuid_by_name_cast
                .get(&cast_name(node_name)?)
                .copied()
                .ok_or_else(|| Error::GraphError(format!("the graph holds no node `{node_name}`")))
        };
        let by_node_uuid = |link: &GraphSnapshotLink| -> Result<RunningLinkBetweenTwoNodesByUuid> {
            RunningLinkBetweenTwoNodesByUuid::of_drawn_link(
                (
                    document_node_uuid_named(&link.source.node)?,
                    &link.source.port,
                    link.source.member.as_deref(),
                ),
                (
                    document_node_uuid_named(&link.target.node)?,
                    &link.target.port,
                    link.target.member.as_deref(),
                ),
            )
        };
        let document_links = graph
            .links
            .iter()
            .map(|link| {
                Ok(LinkOfAGraphDocument {
                    by_node_uuid: by_node_uuid(link)?,
                    as_drawn: link.clone(),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let links_set_aside_before_the_document = self.the_links_set_aside_by_node_uuid();
        for set_aside in &resolution.graph_only_nodes_as_drawn.links_set_aside {
            if !links_set_aside_before_the_document.contains(&by_node_uuid(&set_aside.link)?) {
                return Err(Error::GraphError(format!(
                    "the graph is refused: {}",
                    set_aside.described()
                )));
            }
        }
        Ok(GraphDocumentAcceptedForAReconcile {
            resolution,
            document_node_index_by_uuid,
            document_links,
            links_set_aside_before_the_document,
        })
    }
}

/// Whether one of `modules`, each as Python imports it, declares `node_type`.
fn is_declared_by_one_of(node_type: &NodeClassImportPath, modules: &BTreeSet<String>) -> bool {
    node_type
        .as_str()
        .split_once(':')
        .is_some_and(|(module, _)| modules.contains(module))
}

/// Each node `graph` holds that is not pending deletion, as a reconcile compares it.
fn the_live_nodes_of(graph: &Graph) -> Vec<LiveNodeAsTheGraphHoldsIt> {
    graph
        .traversal()
        .v(())
        .iter()
        .filter(|node| node.stands())
        .map(|node| LiveNodeAsTheGraphHoldsIt {
            node_run_id: node.id.clone(),
            node_uuid: node.node_uuid,
            display_name: node.display_name.clone(),
            node_type: node.node_type.clone(),
            input_values: node.input_values.clone(),
            studio: node.studio.clone(),
        })
        .collect()
}

/// Each link `graph` holds that is not pending deletion, each end its node's UUID; a link of a
/// viewer's display view, the viewer's and not the project's, left out.
fn the_live_links_by_node_uuid_of(
    graph: &Graph,
) -> Vec<(LinkUniqueId, RunningLinkBetweenTwoNodesByUuid)> {
    let node_uuid_of_each_node: HashMap<NodeRunId, Uuid> = graph
        .traversal()
        .v(())
        .iter()
        .map(|node| (node.id.clone(), node.node_uuid))
        .collect();
    graph
        .traversal()
        .e(())
        .iter()
        .filter(|link| graph.stands(link))
        .filter(|link| !is_a_link_of_a_display_view_of_a_viewer(graph, link))
        .filter_map(|link| {
            Some((
                link.id.clone(),
                RunningLinkBetweenTwoNodesByUuid {
                    source_node: *node_uuid_of_each_node.get(link.source.node_run_id())?,
                    source_port: link.source.port_name().to_owned(),
                    source_member: link.source.member().map(str::to_owned),
                    target_node: *node_uuid_of_each_node.get(link.target.node_run_id())?,
                    target_port: link.target.port_name().to_owned(),
                    target_member: link.target.member().map(str::to_owned),
                },
            ))
        })
        .collect()
}

/// Each node `graph` holds as it was given, as [`the_live_nodes_of`] reads them: the comp's
/// function node pool, a compile result, and each viewer's display view, the viewer's and not
/// the project's, left out.
pub(in crate::core::runtime) fn the_live_nodes_as_given_of(
    graph: &Graph,
) -> Vec<LiveNodeAsTheGraphHoldsIt> {
    the_live_nodes_of(graph)
        .into_iter()
        .filter(|live_node| !is_a_node_type_the_runtime_runs_for_itself(&live_node.node_type))
        .collect()
}

/// Each link `graph` holds as it was given, as [`the_live_links_by_node_uuid_of`] reads them,
/// beside the links it is wired as: a link carried through the function node pool once, from
/// its island to its reader, wired as its two links through the pool.
pub(in crate::core::runtime) fn the_live_links_as_given_by_node_uuid_of(
    graph: &Graph,
) -> Vec<LiveLinkAsGiven> {
    let live_links = the_live_links_by_node_uuid_of(graph);
    let live_link_of = |link_id: &LinkUniqueId| {
        live_links
            .iter()
            .find(|(live, _)| live == link_id)
            .map(|(_, live_link)| live_link)
    };
    let carried_links = the_links_carried_through_the_function_node_pool_of(graph);
    let wired_as_a_carried_link: HashSet<&LinkUniqueId> = carried_links
        .iter()
        .flat_map(|carried| {
            [
                &carried.into_the_function_node_pool.id,
                &carried.out_of_the_function_node_pool.id,
            ]
        })
        .collect();
    let carried_links_as_given = carried_links.iter().filter_map(|carried| {
        let into_the_pool = live_link_of(&carried.into_the_function_node_pool.id)?;
        let out_of_the_pool = live_link_of(&carried.out_of_the_function_node_pool.id)?;
        Some(LiveLinkAsGiven {
            link_as_given: RunningLinkBetweenTwoNodesByUuid {
                source_node: into_the_pool.source_node,
                source_port: into_the_pool.source_port.clone(),
                source_member: into_the_pool.source_member.clone(),
                target_node: out_of_the_pool.target_node,
                target_port: out_of_the_pool.target_port.clone(),
                target_member: out_of_the_pool.target_member.clone(),
            },
            wired_as: vec![
                carried.into_the_function_node_pool.id.clone(),
                carried.out_of_the_function_node_pool.id.clone(),
            ],
        })
    });
    live_links
        .iter()
        .filter(|(link_id, _)| !wired_as_a_carried_link.contains(link_id))
        .map(|(link_id, live_link)| LiveLinkAsGiven {
            link_as_given: live_link.clone(),
            wired_as: vec![link_id.clone()],
        })
        .chain(carried_links_as_given)
        .collect()
}

mod links_set_aside_by_a_reconcile;

#[cfg(test)]
mod tests;
