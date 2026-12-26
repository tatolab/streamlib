// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The one executor of a comp graph transaction: each operation staged, applied whole or
//! refused whole, written to the graph documents and committed to the project's history, or
//! applied live to the running projects alone.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Map, Value, json};
use streamlib::sdk::descriptors::{ConvertNodeToInsert, PinLinkOutcome};
use streamlib::sdk::runtime::{
    OperationsOnTheProjectsLoadedInThisRuntime, PortOfANodeOfAType, ProjectLocation,
    RuntimeOperations, WhatALiveConnectMakesOfALink,
};
use streamlib_control_contract::GraphEditMode;
use streamlib_project_repository::{
    AppliedProjectTransaction, COMP_NODE_HELD_COMP_CONFIG_KEY, COMP_NODE_TYPE, CompGraphAction,
    CompGraphActionLinkEnd, CompGraphDocument, CompGraphDocumentGroup, CompGraphDocumentLink,
    CompGraphDocumentLinkEnd, CompGraphDocumentNode, CompGraphDocumentNote,
    CompGraphFragmentPlacement, CompGraphGroupFields, CompGraphLevelOfAPlacedComp,
    CompGraphNodeStudioFields, CompGraphNoteFields, CompGraphOperation, GET_VARIABLE_NODE_TYPE,
    GET_VARIABLE_SET_VARIABLE_CONFIG_KEY, GRAPH_DOCUMENT_FILE_SUFFIX,
    GRAPH_VARIABLE_NAME_CONFIG_KEY, GraphEditComp, GraphOperationOnAComp, NODE_INPUT_VALUES_KEY,
    PREVIOUS_VALUE_NODE_INPUT_PORT, PREVIOUS_VALUE_NODE_OUTPUT_PORT, PREVIOUS_VALUE_NODE_TYPE,
    ProjectAction, ProjectActionIdempotencyKey, ProjectAssetKind, ProjectCompDocumentOperation,
    ProjectOperation, ProjectRelativeAssetPath, ProjectRepositoriesOpenInThisRuntime,
    ProjectRepository, ProjectRepositoryRefusal, ProjectTransactionAsSentAndAnswered,
    ProjectTransactionAuthor, ProjectTransactionLineage, ProjectTransactionLinkMadeUnjudged,
    ProjectTransactionNodeInsertedOnALink, ProjectTransactionReversal,
    asset_references_made_references_into_the_import,
    comp_assets_of_the_project_a_graph_document_places,
    config_holding_the_default_name_of_a_graph_port_or_variable,
    fragment_with_each_node_uuid_kept_by_its_name, graph_document_holds_a_comp_fragment,
    input_values_after_the_set, is_a_node_type_of_the_graph_itself, the_comp_document_of_an_import,
    the_fragment_a_comp_fragment_places, the_input_values_of_a_get_reading,
    the_value_held_on_the_input_or_its_member,
};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    ControlOperationRefusalCode, GraphLinkEndOnTheWire, GraphTransactionAddedGroup,
    GraphTransactionAddedNode, GraphTransactionAddedNote, GraphTransactionConnectedLink,
    GraphTransactionInputOverriddenByALink, GraphTransactionNodeInsertedBecause,
    GraphTransactionSavedValueRetyped, GraphTransactionToolResult,
};
use uuid::Uuid;

use crate::control_operations_on_project_assets::{
    bring_the_loaded_comps_in_line_with_the_comp_documents_of, the_idempotency_key_a_caller_sent,
};
use crate::mcp_project_change_feed::project_transaction_on_the_wire;
use crate::refusal_code_and_place::RefusalCodeAndPlace;

mod connect_asked_at_a_level;
mod contents_edits;
mod former_port_names;
mod graph_request_refusals;
use graph_request_refusals::what_a_graph_action_names;
pub(crate) use graph_request_refusals::{
    GraphRequestRefusal, GraphTransactionRefusal, WhereAnOperationEdits,
    the_level_holds_both_ends_by_uuid,
};
mod fragments_a_changed_module_defines;
mod graph_input_retype_carrying_its_saved_value;
pub(crate) use fragments_a_changed_module_defines::the_refresh_of_each_fragment_a_changed_module_defines;
use graph_input_retype_carrying_its_saved_value::SavedValueRetypesWorkedOutBeforeTheEdit;
mod input_value_sets;
mod input_values_set_live;
mod live_application_and_reversal;
mod pin_group_edits;
mod placements_reconciled_in_the_batch;
use live_application_and_reversal::{ProjectATransactionEdits, the_open_batch_of};
mod comps_each_operation_names;
mod levels_a_request_reaches;
mod ports_of_the_node_a_refusal_names;
mod request_application;
mod request_to_graph_operation;
pub(crate) use comps_each_operation_names::ProjectsTheRuntimeHolds;
use connect_asked_at_a_level::why_each_link_an_edit_makes_at_a_placed_level_goes_unjudged;
pub(crate) use connect_asked_at_a_level::{
    AConnectJudgedInsideAPlacedComp, a_connect_judged_inside_a_placed_comp,
};
mod transaction_answers;

use comps_each_operation_names::{
    CompAnOperationNames, WhereEachOperationApplies, each_operation_apart_from_where_it_applies,
    the_comp_each_operation_names,
};
pub(crate) use former_port_names::the_current_name_of_a_port;
use former_port_names::{
    move_each_former_port_name, the_link_ends_under_their_current_port_names,
    the_placed_comps_with_each_former_port_name_moved, the_request_under_the_current_port_names,
};
use input_value_sets::*;
pub(crate) use request_to_graph_operation::WhatAConnectAsks;
pub(crate) use request_to_graph_operation::the_node_a_connects_end_names;
use request_to_graph_operation::{
    graph_operation_for_the_request, refuse_a_link_the_graph_already_holds,
    the_operation_a_connect_asks,
};
use transaction_answers::{WhatAnAnswerNamesBesideItsOperations, the_links_an_operation_makes};

/// What a `connect` from `source` to `target` at the own level of the running project
/// `project_runtime_operations` runs asks of it, made as a transaction's `connect` makes it on the
/// comp's graph as `rendered_graph` renders it and `level_as_drawn` reads that render: each
/// port under its current name, each node by its UUID, a loop of function nodes closed by a
/// `PreviousValue` node added on it, a link whose pin types connect through a built-in
/// conversion carried through its convert node added on it, and a link the graph already holds
/// refused, in the order [`CompGraphTransactionExecutor::apply_one_request`] takes those
/// steps.
pub(crate) fn what_a_connect_asks_of_the_running_project(
    source: CompGraphActionLinkEnd,
    target: CompGraphActionLinkEnd,
    rendered_graph: &Value,
    level_as_drawn: &CompGraphDocument,
    project_runtime_operations: &dyn RuntimeOperations,
) -> Result<WhatAConnectAsks, GraphRequestRefusal> {
    what_a_connect_asks_at_a_level(
        source,
        target,
        rendered_graph,
        level_as_drawn,
        project_runtime_operations,
        &|link| the_convert_node_a_live_connect_places(project_runtime_operations, link),
    )
}

/// What a `connect` from `source` to `target` asks of `level_as_drawn`, a level of the running
/// project `project_runtime_operations` runs as drawn, made as
/// [`what_a_connect_asks_of_the_running_project`] makes it, the convert node a link needs as
/// `convert_node_a_link_needs` says.
fn what_a_connect_asks_at_a_level(
    source: CompGraphActionLinkEnd,
    target: CompGraphActionLinkEnd,
    rendered_graph: &Value,
    level_as_drawn: &CompGraphDocument,
    project_runtime_operations: &dyn RuntimeOperations,
    convert_node_a_link_needs: &ConvertNodeALinkOfTheRunningProjectNeeds<'_>,
) -> Result<WhatAConnectAsks, GraphRequestRefusal> {
    let no_node_by_label = HashMap::new();
    let (source, target) = the_link_ends_under_their_current_port_names(
        source,
        target,
        level_as_drawn,
        &no_node_by_label,
        project_runtime_operations,
    );
    let asked = the_operation_a_connect_asks(
        &source,
        &target,
        level_as_drawn,
        &no_node_by_label,
        &|| Ok(the_function_nodes_of_the_render(rendered_graph)),
        convert_node_a_link_needs,
        &|_| Ok(()),
    )?;
    if let WhatAConnectAsks::Link(link) = &asked {
        refuse_a_link_the_graph_already_holds(level_as_drawn, link)?;
    }
    Ok(asked)
}

/// The convert node a transaction's `connect` places on `link`, a link of the running comp
/// `project_runtime_operations` runs whose nodes it runs, when its two typed ends connect only through a
/// built-in conversion; the refusal of such a link that the island checks of the two links
/// through that node refuse; `None` for any other link, a refused one among them, which
/// `connect` then refuses as it judges it.
fn the_convert_node_a_live_connect_places(
    project_runtime_operations: &dyn RuntimeOperations,
    link: &CompGraphDocumentLink,
) -> Result<Option<ConvertNodeToInsert>, GraphRequestRefusal> {
    match project_runtime_operations.what_a_live_connect_makes_of_the_link(link) {
        Ok(WhatALiveConnectMakesOfALink::Makes(Some(verdict))) => match verdict.outcome {
            PinLinkOutcome::ConnectsThroughConvertNode(convert_node) => Ok(Some(*convert_node)),
            PinLinkOutcome::Connects
            | PinLinkOutcome::ConnectsWithFreeConversion(_)
            | PinLinkOutcome::Refused(_) => Ok(None),
        },
        Ok(_) => Ok(None),
        Err(refusal)
            if project_runtime_operations
                .the_verdict_of_a_link_between_two_running_nodes(link)
                .is_some_and(|verdict| {
                    matches!(
                        verdict.outcome,
                        PinLinkOutcome::ConnectsThroughConvertNode(_)
                    )
                }) =>
        {
            Err(refusal.into())
        }
        Err(_) => Ok(None),
    }
}

/// Why a transaction's `connect` places no convert node on a link only one bridges.
#[derive(Clone, Copy)]
enum WhyConnectPlacesNoConvertNode {
    /// The link is inside a placed comp, not at the comp's own level.
    TheLinkIsAtAPlacedLevel,
    /// An earlier operation of the transaction has the project take its edits through its
    /// staged graph.
    TheCompTakesItsEditsThroughItsStagedGraph,
}

/// The refusal of a link only `convert_node` bridges, which `connect` does not place `because`.
fn the_refusal_of_a_link_only_a_convert_node_bridges(
    convert_node: &ConvertNodeToInsert,
    because: WhyConnectPlacesNoConvertNode,
) -> GraphRequestRefusal {
    let words = match because {
        WhyConnectPlacesNoConvertNode::TheLinkIsAtAPlacedLevel => format!(
            "{}: `connect` places that node itself only at a comp's own level, and this link \
             is inside a placed comp; add the node and its two links there yourself",
            convert_node.refusal_without_it
        ),
        WhyConnectPlacesNoConvertNode::TheCompTakesItsEditsThroughItsStagedGraph => format!(
            "{}, or connect the link in a transaction of its own: `connect` places that node \
             itself only on a project that takes the edit live, and an earlier operation of this \
             transaction has the comp take its edits through its staged graph",
            convert_node.refusal_without_it
        ),
    };
    GraphRequestRefusal::coded(
        RefusalCodeAndPlace::coded(ControlOperationRefusalCode::LinkPinTypesDoNotConnect),
        words,
    )
}

/// Refuse `link`, drawn at `level_as_drawn`, before anything is written, as the project's own
/// level refuses a link made live, when its two typed ends, judged by the ports the node types
/// of that level state as the running project `project_runtime_operations` resolves them, and not by the
/// settings any of those nodes holds, do not connect as they are: one only a convert node
/// bridges, which `connect` does not place there `because`, and any their pin types refuse. A
/// link either end of which is untyped, or no node of the level, is left to the project to judge
/// as it takes the edit.
fn refuse_a_link_judged_by_the_node_types_of_its_level(
    project_runtime_operations: &dyn RuntimeOperations,
    level_as_drawn: &CompGraphDocument,
    link: &CompGraphDocumentLink,
    because: WhyConnectPlacesNoConvertNode,
) -> Result<(), GraphRequestRefusal> {
    let (Ok(source), Ok(target)) = (
        level_as_drawn.node(link.source.node),
        level_as_drawn.node(link.target.node),
    ) else {
        return Ok(());
    };
    let verdict = project_runtime_operations.the_verdict_of_a_link_between_two_node_types(
        PortOfANodeOfAType {
            node_name: &source.name,
            node_type: &source.node_type,
            port: &link.source.port,
        },
        PortOfANodeOfAType {
            node_name: &target.name,
            node_type: &target.node_type,
            port: &link.target.port,
        },
    );
    match verdict.map(|verdict| verdict.outcome) {
        Some(PinLinkOutcome::ConnectsThroughConvertNode(convert_node)) => Err(
            the_refusal_of_a_link_only_a_convert_node_bridges(&convert_node, because),
        ),
        Some(PinLinkOutcome::Refused(refusal)) => {
            Err(streamlib::sdk::error::Error::PinLinkRefused(refusal).into())
        }
        Some(PinLinkOutcome::Connects | PinLinkOutcome::ConnectsWithFreeConversion(_)) | None => {
            Ok(())
        }
    }
}

/// One graph operation applied: the operation its answer reports, as the comp it names draws
/// it; what it made on that running project; the project operations it records, in order; the
/// link that overrides the input value it sets, when one feeds that input; and each link it made
/// without judging it, with why, as the project draws it and as the transaction keeps it.
struct OneGraphRequestApplied {
    operation_answered: CompGraphOperation,
    applied_live: Option<OneOperationAppliedLive>,
    project_operations: Vec<ProjectOperation>,
    overridden_by_a_link: Option<GraphTransactionInputOverriddenByALink>,
    links_made_unjudged: Vec<(CompGraphDocumentLink, String)>,
    links_made_unjudged_as_kept: Vec<ProjectTransactionLinkMadeUnjudged>,
    saved_value_retyped: Option<GraphTransactionSavedValueRetyped>,
}

/// One operation made on a running project, and the value set live on the input it set that it
/// replaced, which its reversal sets live again once the saved value is back.
struct OneOperationAppliedLive {
    operation: CompGraphOperation,
    live_value_it_replaced: Option<streamlib::sdk::graph::input_values::InputValueToSetLive>,
}

impl OneOperationAppliedLive {
    /// `operation`, made on a running comp, replacing no value set live.
    fn replacing_no_live_value(operation: CompGraphOperation) -> Self {
        Self {
            operation,
            live_value_it_replaced: None,
        }
    }
}

/// The comp a collapse saves: its comp asset, its graph document, and the operation
/// writing that document into the project.
struct PlacedCompACollapseSaves {
    placed_comp: Uuid,
    document: CompGraphDocument,
    creation: ProjectOperation,
}

/// The location of each project of `listings` that has one, by its project id.
fn the_location_of_each_listed_project(
    listings: Vec<streamlib::sdk::runtime::OpenProjectListing>,
) -> HashMap<String, ProjectLocation> {
    listings
        .into_iter()
        .filter_map(|listing| Some((listing.project_id, listing.project_location?)))
        .collect()
}

/// The graph document of the comp asset `project` as the transaction has staged it: a loaded
/// project's, one staged for a project not running, or the project's own.
fn the_staged_graph_of_the_comp(
    the_comp: Uuid,
    the_comps: &BTreeMap<String, ProjectATransactionEdits>,
    staged_graph_of_each_comp_not_running: &BTreeMap<Uuid, CompGraphDocument>,
    project_repository: &ProjectRepository,
) -> Result<CompGraphDocument, GraphRequestRefusal> {
    if let Some(held) = the_comps
        .values()
        .find(|held| held.project_location.comp_asset == the_comp)
    {
        return Ok(held.staged_graph.clone());
    }
    if let Some(staged) = staged_graph_of_each_comp_not_running.get(&the_comp) {
        return Ok(staged.clone());
    }
    Ok(project_repository.comp_graph_document(the_comp)?)
}

/// The graph document of the comp a comp fragment's `held_comp`, its config's `comp`,
/// places: one of the project as the transaction has staged it, or one of an import as its
/// folder holds it, each asset it references made a reference into that import.
fn the_document_a_placed_comp_holds(
    held_comp: &Value,
    the_comps: &BTreeMap<String, ProjectATransactionEdits>,
    staged_graph_of_each_comp_not_running: &BTreeMap<Uuid, CompGraphDocument>,
    project_repository: &ProjectRepository,
) -> Result<CompGraphDocument, GraphRequestRefusal> {
    let the_comp = held_comp["asset"]
        .as_str()
        .and_then(|asset| Uuid::parse_str(asset).ok())
        .ok_or("a placed comp names its comp asset under `asset`")?;
    match held_comp.get("from") {
        None => the_staged_graph_of_the_comp(
            the_comp,
            the_comps,
            staged_graph_of_each_comp_not_running,
            project_repository,
        ),
        Some(from) => {
            let from = from
                .as_str()
                .and_then(|from| Uuid::parse_str(from).ok())
                .ok_or("a placed comp's `from` is no project's UUID")?;
            let (mut document, _) = the_comp_document_of_an_import(
                project_repository.project_directory(),
                from,
                the_comp,
            )?;
            asset_references_made_references_into_the_import(&mut document, from);
            Ok(CompGraphDocument::from_value(document)?)
        }
    }
}

/// The type, name and input values of the node `edit` adds, or the config it sets on one, when
/// that node runs as a node of its type.
fn the_graph_node_an_edit_adds_or_configures(
    edit: &CompGraphOperation,
    document: &CompGraphDocument,
) -> Option<(String, String, Map<String, Value>)> {
    let (node_type, node_name, input_values, holds_a_fragment) = match edit {
        CompGraphOperation::AddNode { node, .. } => (
            node.node_type.clone(),
            node.name.clone(),
            node.input_values.clone(),
            node.fragment.is_some(),
        ),
        CompGraphOperation::SetNodeConfig { node, to, .. } => {
            let configured = document.node(*node).ok()?;
            (
                configured.node_type,
                configured.name,
                to.as_object().cloned().unwrap_or_default(),
                configured.fragment.is_some(),
            )
        }
        _ => return None,
    };
    let names_a_node = !holds_a_fragment
        && node_type != COMP_NODE_TYPE
        && !is_a_node_type_of_the_graph_itself(&node_type);
    names_a_node.then_some((node_type, node_name, input_values))
}

/// What an answer names of a node an operation adds beside its UUID: the `as` its caller gave
/// it, and why a `connect` inserted it, when one did.
struct WhatTheAnswerNamesOfAnAddedNode {
    /// The node's UUID in the document that holds it, which a transaction keeps.
    node_in_its_document: Uuid,
    label: Option<String>,
    inserted_because: Option<GraphTransactionNodeInsertedBecause>,
}

/// Each node of `what_the_answer_names_of_each_added_node` a `connect` inserted on its link, and
/// why, in the order of their UUIDs, as a transaction keeps them for an action sent again.
fn the_nodes_inserted_on_links(
    what_the_answer_names_of_each_added_node: &HashMap<Uuid, WhatTheAnswerNamesOfAnAddedNode>,
) -> Vec<ProjectTransactionNodeInsertedOnALink> {
    let mut inserted: Vec<ProjectTransactionNodeInsertedOnALink> =
        what_the_answer_names_of_each_added_node
            .values()
            .filter_map(|named| {
                Some(ProjectTransactionNodeInsertedOnALink {
                    node: named.node_in_its_document,
                    inserted_because: named.inserted_because?,
                })
            })
            .collect();
    inserted.sort_by_key(|inserted| inserted.node);
    inserted
}

/// Record what the answer names of the node `operation` adds, its `label` and why a `connect`
/// inserted it, under the UUID `drawn_uuid_of` gives it, in
/// `what_the_answer_names_of_each_added_node`, when it names anything.
fn record_what_the_answer_names_of_the_node_the_operation_adds(
    label: Option<String>,
    inserted_because: Option<GraphTransactionNodeInsertedBecause>,
    operation: &CompGraphOperation,
    drawn_uuid_of: &dyn Fn(Uuid) -> Uuid,
    what_the_answer_names_of_each_added_node: &mut HashMap<Uuid, WhatTheAnswerNamesOfAnAddedNode>,
) {
    let added_node = match operation {
        CompGraphOperation::AddNode { node, .. } => Some(node.id),
        CompGraphOperation::FoldIntoFragment { fold } => fold.fragment_node(),
        _ => None,
    };
    let Some(node_in_its_document) = added_node else {
        return;
    };
    if label.is_some() || inserted_because.is_some() {
        what_the_answer_names_of_each_added_node.insert(
            drawn_uuid_of(node_in_its_document),
            WhatTheAnswerNamesOfAnAddedNode {
                node_in_its_document,
                label,
                inserted_because,
            },
        );
    }
}

/// What a graph transaction works through on its blocking task.
pub(crate) struct CompGraphTransactionExecutor<'transaction> {
    pub(crate) operations_on_the_loaded_projects:
        &'transaction dyn OperationsOnTheProjectsLoadedInThisRuntime,
    pub(crate) project_repositories: &'transaction ProjectRepositoriesOpenInThisRuntime,
    pub(crate) async_runtime: &'transaction tokio::runtime::Handle,
}

/// Held by a transaction making a contents edit, from asking its first node to applying its
/// last value set: a node answers each edit with the whole of the input it keeps it in, so two
/// such transactions committed out of order would lose the earlier's edit.
static CONTENTS_EDITS_IN_ORDER: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

impl CompGraphTransactionExecutor<'_> {
    /// Apply `requests` as one transaction by `author`; committed under an `idempotency_key`
    /// the project's history already holds, it applies nothing and answers that transaction.
    pub(crate) fn apply(
        &self,
        requests: Vec<CompGraphAction<GraphEditComp>>,
        mode: GraphEditMode,
        author: &ProjectTransactionAuthor,
        idempotency_key: Option<&ProjectActionIdempotencyKey>,
    ) -> Result<GraphTransactionToolResult, GraphTransactionRefusal> {
        if requests.is_empty() {
            return Err(GraphTransactionRefusal::of_the_whole_transaction(
                "a transaction holds at least one operation".to_owned(),
            ));
        }
        let listings = self.operations_on_the_loaded_projects.list_open_projects();
        let (requests, where_each_applies) = each_operation_apart_from_where_it_applies(
            the_comp_each_operation_names(requests, &listings)?,
        );
        let project_id_of_each_request = &where_each_applies.project_id_of_each_request;
        let project_locations = the_location_of_each_listed_project(listings);
        let makes_a_contents_edit = requests
            .iter()
            .any(|request| matches!(request, CompGraphAction::EditNodeContents { .. }));
        // Held from the first node asked to the last value set applied, so contents edits are
        // committed in the order their nodes made them.
        let _contents_edits_in_order =
            makes_a_contents_edit.then(|| CONTENTS_EDITS_IN_ORDER.lock());
        if makes_a_contents_edit
            && mode == GraphEditMode::Commit
            && let Some(applied_before) = self.the_transaction_applied_before_under(
                idempotency_key,
                project_id_of_each_request,
                &project_locations,
            )?
        {
            return Ok(applied_before);
        }
        let requests = if makes_a_contents_edit {
            self.with_each_contents_edit_made_by_its_node(
                requests,
                project_id_of_each_request,
                &project_locations,
                mode,
            )?
        } else {
            requests
        };
        self.apply_to_the_comps_each_names(
            requests,
            &where_each_applies,
            &project_locations,
            mode,
            author,
            idempotency_key,
        )
        .map_err(|refusal| {
            self.suggesting_the_ports_of_the_node_type_a_port_not_found_names(
                refusal,
                project_id_of_each_request,
                &project_locations,
            )
        })
    }

    /// The answer of the transaction the projects' project committed under `idempotency_key`,
    /// looked up before any node is asked to make a contents edit, so a replay asks none;
    /// `None` without a key or while the project holds none under it.
    fn the_transaction_applied_before_under(
        &self,
        idempotency_key: Option<&ProjectActionIdempotencyKey>,
        project_id_of_each_request: &[String],
        project_locations: &HashMap<String, ProjectLocation>,
    ) -> Result<Option<GraphTransactionToolResult>, GraphTransactionRefusal> {
        if idempotency_key.is_none() {
            return Ok(None);
        }
        let mut project_ids: Vec<String> = project_id_of_each_request.to_vec();
        project_ids.dedup();
        let project_repository = self
            .the_one_project_the_comps_belong_to(&project_ids, project_locations)
            .map_err(GraphTransactionRefusal::of_the_whole_transaction)?;
        let project_repository_held = project_repository.lock();
        Ok(project_repository_held
            .the_transaction_applied_under_a_key_the_caller_sent(idempotency_key)?
            .map(|applied_before| {
                self.the_answer_of_a_graph_transaction_applied_before(
                    &project_repository_held,
                    applied_before,
                )
            }))
    }

    /// Apply `requests`, each on the open project and comp `where_each_applies` names at its place,
    /// as one transaction by `author`.
    fn apply_to_the_comps_each_names(
        &self,
        requests: Vec<CompGraphAction>,
        where_each_applies: &WhereEachOperationApplies,
        project_locations: &HashMap<String, ProjectLocation>,
        mode: GraphEditMode,
        author: &ProjectTransactionAuthor,
        idempotency_key: Option<&ProjectActionIdempotencyKey>,
    ) -> Result<GraphTransactionToolResult, GraphTransactionRefusal> {
        let WhereEachOperationApplies {
            project_id_of_each_request,
            comp_each_request_names,
        } = where_each_applies;
        let mut project_ids_in_order: Vec<String> = Vec::new();
        for project_id in project_id_of_each_request {
            if !project_ids_in_order.contains(project_id) {
                project_ids_in_order.push(project_id.clone());
            }
        }
        if mode == GraphEditMode::Live {
            self.refuse_an_input_set_twice_in_a_live_transaction(
                &requests,
                project_id_of_each_request,
            )?;
        }
        if mode == GraphEditMode::Live
            && let Some(applied) = self.apply_input_values_set_live_apart_from_the_graph(
                &requests,
                project_id_of_each_request,
            )?
        {
            return Ok(applied);
        }
        let project_repository = match mode {
            GraphEditMode::Live => None,
            GraphEditMode::Commit => Some(
                self.the_one_project_the_comps_belong_to(&project_ids_in_order, project_locations)
                    .map_err(GraphTransactionRefusal::of_the_whole_transaction)?,
            ),
        };
        let requests_and_the_project_id_each_names: Vec<(CompGraphAction, String)> = requests
            .into_iter()
            .zip(project_id_of_each_request.iter().cloned())
            .collect();
        let saved_value_retypes_worked_out_before_the_edit = self
            .the_saved_value_retypes_worked_out_before_the_edit(
                &requests_and_the_project_id_each_names,
                project_locations,
                project_repository.as_ref(),
            );
        let mut project_repository_held = project_repository.as_ref().map(|held| held.lock());
        if let Some(project_repository_held) = project_repository_held.as_deref()
            && let Some(applied_before) = project_repository_held
                .the_transaction_applied_under_a_key_the_caller_sent(idempotency_key)?
        {
            return Ok(self.the_answer_of_a_graph_transaction_applied_before(
                project_repository_held,
                applied_before,
            ));
        }
        let applied = self.apply_the_requests(
            request_application::TheRequestsOfATransaction {
                requests_and_the_project_id_each_names,
                comp_each_request_names,
                saved_value_retypes_worked_out_before_the_edit:
                    &saved_value_retypes_worked_out_before_the_edit,
            },
            mode,
            author,
            idempotency_key,
            project_locations,
            project_repository_held.as_deref_mut(),
        )?;
        if let Some(project_repository_held) = project_repository_held {
            let edited_project_directory =
                project_repository_held.project_directory().to_path_buf();
            drop(project_repository_held);
            self.operations_on_the_loaded_projects
                .bring_the_projects_the_project_runs_as_its_own_in_line_with_what_it_places(
                    &edited_project_directory,
                );
        }
        Ok(applied)
    }

    /// Bring each loaded comp whose graph holds a comp fragment, of the project at
    /// `edited_project_directory` or of a project enclosing it as an import, to the comps its
    /// fragments reference, as their graph documents are on disk now. A comp that refuses
    /// keeps its live graph as it was, and the refusal is logged. The comps the edited project
    /// runs as its own are then brought in line with what its comps place.
    pub(crate) fn reconcile_each_loaded_comp_holding_a_comp_fragment(
        &self,
        edited_project_directory: &std::path::Path,
    ) {
        for loaded_project in
            self.the_loaded_comps_holding_a_comp_fragment_an_edit_reaches(edited_project_directory)
        {
            if let Err(refusal) = self.async_runtime.block_on(
                loaded_project
                    .project_runtime_operations
                    .reconcile_each_comp_fragment_to_the_comp_it_references_live(),
            ) {
                tracing::warn!(
                    the_comp = %loaded_project.project_id,
                    comp_asset = %loaded_project.project_location.comp_asset,
                    %refusal,
                    "a loaded comp's fragments were not brought to the comps they reference; \
                     its live graph is kept as it was until its next load"
                );
            }
        }
        self.operations_on_the_loaded_projects
            .bring_the_projects_the_project_runs_as_its_own_in_line_with_what_it_places(
                edited_project_directory,
            );
    }

    /// Each loaded comp, of the project at `edited_project_directory` or of a project
    /// enclosing it as an import, whose live graph holds a comp fragment: each an edit of the
    /// project's comps can reach through a placement.
    pub(super) fn the_loaded_comps_holding_a_comp_fragment_an_edit_reaches(
        &self,
        edited_project_directory: &std::path::Path,
    ) -> Vec<LoadedCompHoldingACompFragment> {
        self.operations_on_the_loaded_projects
            .list_open_projects()
            .into_iter()
            .filter(|listing| listing.node_count.is_some())
            .filter_map(|listing| {
                let project_location = listing.project_location?;
                if !edited_project_directory.starts_with(&project_location.project_directory) {
                    return None;
                }
                let project_runtime_operations = self
                    .operations_on_the_loaded_projects
                    .runtime_operations_of_the_project_a_call_names(&listing.project_id)
                    .ok()?;
                let live_graph = self
                    .async_runtime
                    .block_on(project_runtime_operations.to_json_async())
                    .ok()?;
                graph_document_holds_a_comp_fragment(&live_graph).then_some(
                    LoadedCompHoldingACompFragment {
                        project_id: listing.project_id,
                        project_location,
                        project_runtime_operations,
                        live_graph,
                    },
                )
            })
            .collect()
    }

    /// The project of the first of `project_ids` that is a loaded comp of a project.
    pub(crate) fn the_project_of_the_first_comp_asset_of(
        &self,
        comp_assets: &[Uuid],
    ) -> Option<Uuid> {
        let project_of_each_loaded_comp_asset: HashMap<Uuid, Uuid> = self
            .the_location_of_each_loaded_project()
            .into_values()
            .map(|project_location| (project_location.comp_asset, project_location.project))
            .collect();
        comp_assets
            .iter()
            .find_map(|comp_asset| project_of_each_loaded_comp_asset.get(comp_asset).copied())
    }

    /// The location of each listed project by its project id.
    fn the_location_of_each_loaded_project(&self) -> HashMap<String, ProjectLocation> {
        the_location_of_each_listed_project(
            self.operations_on_the_loaded_projects.list_open_projects(),
        )
    }

    /// The comp id of each of the project `project`'s loaded comps, by its comp asset.
    pub(crate) fn the_project_id_of_each_loaded_comp_asset(
        &self,
        project: Uuid,
    ) -> HashMap<Uuid, String> {
        self.operations_on_the_loaded_projects
            .list_open_projects()
            .into_iter()
            .filter(|listing| listing.node_count.is_some())
            .filter_map(|listing| {
                let project_location = listing.project_location?;
                (project_location.project == project)
                    .then_some((project_location.comp_asset, listing.project_id))
            })
            .collect()
    }

    /// The running operations of the loaded comp `named` names, by its id or its asset, or of
    /// the open project running the comp it names by its asset.
    pub(super) fn the_operations_running(&self, named: &str) -> Option<Arc<dyn RuntimeOperations>> {
        let listings = self.operations_on_the_loaded_projects.list_open_projects();
        let (_, project_id, _) = ProjectsTheRuntimeHolds::listed_in(&listings)
            .the_comp_or_the_comp_named(&GraphEditComp::parse(named.to_owned()))
            .ok()?;
        self.operations_on_the_loaded_projects
            .runtime_operations_of_the_project_a_call_names(&project_id)
            .ok()
    }

    /// `project_id_of_each_loaded_comp_asset`, the project `project`'s, with each top-level
    /// comp of the project `project_repository` holds under the id of the open project running
    /// it.
    pub(super) fn the_project_id_running_each_comp_and_each_loaded_comp_asset(
        &self,
        project: Uuid,
        project_id_of_each_loaded_comp_asset: &HashMap<Uuid, String>,
        project_repository: &ProjectRepository,
    ) -> HashMap<Uuid, String> {
        let mut running_each = project_id_of_each_loaded_comp_asset.clone();
        if let Some(project_running) = project_id_of_each_loaded_comp_asset.get(&project)
            && let Ok(comps) = streamlib_project_repository::the_top_level_comp_documents(
                project_repository.project_directory(),
                project,
            )
        {
            for comp in comps {
                running_each
                    .entry(comp.comp_asset(project))
                    .or_insert_with(|| project_running.clone());
            }
        }
        running_each
    }

    /// The project every project of `project_ids` belongs to, its one writer, refused for
    /// projects of two projects.
    fn the_one_project_the_comps_belong_to(
        &self,
        project_ids: &[String],
        project_locations: &HashMap<String, ProjectLocation>,
    ) -> Result<streamlib_project_repository::ProjectRepositoryOneWriterAtATime, GraphRequestRefusal>
    {
        let mut project: Option<&ProjectLocation> = None;
        for project_id in project_ids {
            let project_location = match project_locations.get(project_id) {
                None => {
                    return Err(self
                        .operations_on_the_loaded_projects
                        .runtime_operations_of_the_project_a_call_names(project_id)
                        .err()
                        .map_or_else(
                            || format!("project `{project_id}` is not loaded").into(),
                            GraphRequestRefusal::from,
                        ));
                }
                Some(project_location) => project_location,
            };
            match project {
                Some(first) if first.project != project_location.project => {
                    return Err(format!(
                        "a transaction edits the projects of one project, and `{project_id}` is \
                         of the project {} while `{}` is of {}",
                        project_location.project, project_ids[0], first.project
                    )
                    .into());
                }
                _ => project = Some(project_location),
            }
        }
        let project = project.ok_or("a transaction holds at least one operation")?;
        Ok(self
            .project_repositories
            .the_project_repository_at(&project.project_directory)?)
    }
}

/// A run of one of a comp's graph generators, `(generator, fragment name, promoted settings)`,
/// answering the fragment node it placed or the refusal.
type GraphGeneratorRunOfTheComp<'the_comp> = dyn Fn(&str, Option<&str>, &Map<String, Value>) -> Result<Value, GraphRequestRefusal>
    + 'the_comp;

/// The placement of an imported comp under the fragment node `(fragment node, held comp)`
/// names, `held_comp` its config's `comp`: the fragment it places and the comp's name.
type ImportedProjectPlacement<'repository> =
    dyn Fn(Uuid, &Value) -> Result<(Value, String), GraphRequestRefusal> + 'repository;

/// The graph document of the comp a comp fragment places, from its config's `comp`.
type DocumentOfAPlacedComp<'repository> =
    dyn Fn(&Value) -> Result<CompGraphDocument, GraphRequestRefusal> + 'repository;

/// The pin type an output port of the running project carries, read from its `graph`; `None`
/// for one of no one type yet.
type PinTypeOfAnOutputPortOfTheRunningProject<'the_comp> =
    dyn Fn(&CompGraphDocumentLinkEnd) -> Result<Option<Value>, GraphRequestRefusal> + 'the_comp;

/// The UUID of each node the running comp's `graph` renders as a function node.
type FunctionNodesOfTheRunningProject<'the_comp> =
    dyn Fn() -> Result<HashSet<Uuid>, GraphRequestRefusal> + 'the_comp;

/// The built-in convert node a transaction's `connect` places on a link of the running project,
/// when its two ends' pin types connect only through one, or the refusal of such a link that
/// `connect` cannot carry through it; `None` for a link the running project does not judge so,
/// which is connected, or refused, as it is.
type ConvertNodeALinkOfTheRunningProjectNeeds<'the_comp> = dyn Fn(&CompGraphDocumentLink) -> Result<Option<ConvertNodeToInsert>, GraphRequestRefusal>
    + 'the_comp;

/// The refusal, before anything is written, of a link a transaction's `connect` cannot have the
/// running project judge as it makes it; `Ok` for any other link, which the project judges.
type RefusalOfALinkJudgedBeforeCommit<'the_comp> =
    dyn Fn(&CompGraphDocumentLink) -> Result<(), GraphRequestRefusal> + 'the_comp;

/// What building a graph request's operation reads of the running comp and its project.
struct WhatAGraphRequestReadsOfItsCompAndProject<'reads> {
    run_the_graph_generator: &'reads GraphGeneratorRunOfTheComp<'reads>,
    place_the_imported_project: &'reads ImportedProjectPlacement<'reads>,
    document_of_a_placed_comp: &'reads DocumentOfAPlacedComp<'reads>,
    pin_type_of_an_output_port: &'reads PinTypeOfAnOutputPortOfTheRunningProject<'reads>,
    function_nodes_of_the_running_project: &'reads FunctionNodesOfTheRunningProject<'reads>,
    convert_node_a_link_needs: &'reads ConvertNodeALinkOfTheRunningProjectNeeds<'reads>,
    refuse_a_link_judged_before_commit: &'reads RefusalOfALinkJudgedBeforeCommit<'reads>,
}

/// The UUID of each node `rendered_graph`, a comp's `graph` render, renders as a function
/// node, at any level of the fragments it holds.
fn the_function_nodes_of_the_render(rendered_graph: &Value) -> HashSet<Uuid> {
    let mut function_nodes = HashSet::new();
    the_function_nodes_rendered_in(rendered_graph, &mut function_nodes);
    function_nodes
}

/// The UUID of each node `rendered_level`, a level of a comp's `graph` render, renders as a
/// function node, at any level of the fragments it holds.
fn the_function_nodes_rendered_in(rendered_level: &Value, function_nodes: &mut HashSet<Uuid>) {
    for rendered_node in rendered_level["nodes"].as_array().into_iter().flatten() {
        if rendered_node["kind"] == "function"
            && let Some(node) = rendered_node["id"]
                .as_str()
                .and_then(|id| Uuid::parse_str(id).ok())
        {
            function_nodes.insert(node);
        }
        the_function_nodes_rendered_in(&rendered_node["fragment"], function_nodes);
    }
}

/// The pin type the output port `end` carries in `rendered_graph`, a project's `graph` render, its
/// node at any level of the fragments the render holds: the type the render serves on the port,
/// else the one type the port's node type declares, as `ports_of_a_node_type` reads the type;
/// `None` for a port of no one type yet. Refused for a node the render does not hold.
fn the_pin_type_of_an_output_port_in(
    rendered_graph: &Value,
    end: &CompGraphDocumentLinkEnd,
    ports_of_a_node_type: &dyn Fn(&str) -> Option<streamlib::sdk::graph::GraphNodePorts>,
) -> Result<Option<Value>, String> {
    fn the_rendered_node_at_any_level<'render>(
        rendered_level: &'render Value,
        node: &str,
    ) -> Option<&'render Value> {
        rendered_level["nodes"]
            .as_array()
            .into_iter()
            .flatten()
            .find_map(|rendered_node| {
                if rendered_node["id"] == node {
                    Some(rendered_node)
                } else {
                    the_rendered_node_at_any_level(&rendered_node["fragment"], node)
                }
            })
    }
    let node = end.node.to_string();
    let rendered_node = the_rendered_node_at_any_level(rendered_graph, &node).ok_or_else(|| {
        format!(
            "the running comp holds no node {node}, so the subgraph port carrying its output \
             `{}` cannot be declared",
            end.port
        )
    })?;
    let served = rendered_node["ports"]["outputs"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|port| port["name"] == end.port.as_str())
        .map(|port| &port["pin_type"])
        .filter(|pin_type| !pin_type.is_null())
        .cloned();
    Ok(served.or_else(|| {
        let declared = ports_of_a_node_type(rendered_node["type"].as_str()?)?
            .outputs
            .into_iter()
            .find(|port| port.name == end.port)?
            .pin?;
        serde_json::to_value(declared.pin_type).ok()
    }))
}

/// The fragment the comp fragment node `fragment_node` places for `held_comp`,
/// `{"asset", "from"}`, in a comp of the project at `project_directory`, and the name the
/// imported project's file gives it.
fn the_fragment_an_imported_comp_places(
    project_directory: &std::path::Path,
    fragment_node: Uuid,
    held_comp: &Value,
) -> Result<(Value, String), GraphRequestRefusal> {
    let from = held_comp["from"]
        .as_str()
        .and_then(|from| Uuid::parse_str(from).ok())
        .ok_or("an imported comp names the project it is imported from under `from`")?;
    let comp_asset = held_comp["asset"]
        .as_str()
        .and_then(|asset| Uuid::parse_str(asset).ok())
        .ok_or("an imported comp names its comp asset under `asset`")?;
    let (_, comp_name) = the_comp_document_of_an_import(project_directory, from, comp_asset)?;
    let fragment =
        the_fragment_a_comp_fragment_places(project_directory, fragment_node, held_comp)?;
    Ok((fragment, comp_name))
}

/// A loaded comp whose live graph holds a comp fragment, beside that live graph.
pub(super) struct LoadedCompHoldingACompFragment {
    pub(super) project_id: String,
    pub(super) project_location: ProjectLocation,
    pub(super) project_runtime_operations: Arc<dyn RuntimeOperations>,
    pub(super) live_graph: Value,
}

#[cfg(test)]
mod tests;
