// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! `check_link`: what `connect` would answer for one link, judged against the stream's running
//! graph, or the placed stream's level it is inside, by the engine's own judgment of a
//! connect, and made nowhere; and that one judgment of a link on a running graph, which
//! `check_link_candidates` makes of each candidate.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};
use streamlib::sdk::error::PortDirection;
use streamlib::sdk::graph::cast_exposed_name_to_url_safe;
use streamlib::sdk::runtime::{ANodeTypesPort, RuntimeOperations, WhatALiveConnectMakesOfALink};
use streamlib_control_contract::{CheckLink, CheckLinkRequest, Connect, ControlOperation};
use streamlib_project_repository::{
    CompGraphActionLinkEnd, CompGraphDocument, CompGraphDocumentLinkEnd, GraphEditComp,
    ProjectRepositoriesOpenInThisRuntime,
};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    ControlOperationRefusalCode, GraphNodePortOnTheWire, GraphNodePortsOnTheWire, GraphOnTheWire,
    GraphTransactionNodeInsertedBecause, LinkCheckResult,
};
use uuid::Uuid;

use crate::comp_graph_transaction_executor::{
    AConnectJudgedInsideAPlacedComp, GraphRequestRefusal, GraphTransactionRefusal,
    ProjectsTheRuntimeHolds, WhatAConnectAsks, WhereAnOperationEdits,
    a_connect_judged_inside_a_placed_comp, the_current_name_of_a_port,
    the_level_holds_both_ends_by_uuid, the_node_a_connects_end_names,
    what_a_connect_asks_of_the_running_project,
};
use crate::control_operation_dispatcher::{ControlOperationDispatcher, ControlOperationRefusal};
use crate::refusal_code_and_place::RefusalCodeAndPlace;

/// Why a link is not checked yet, in the runtime's words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LinkNotCheckedYet {
    /// It is inside a placed stream, under a non-empty `level`, which only `check_link` judges.
    InsideAPlacedComp,
    /// It closes a loop of function nodes, which `connect` closes through a `PreviousValue`
    /// node it adds.
    ClosesALoopOfFunctionNodes,
    /// A connect would make it without judging it, for the reason held, in the runtime's words.
    ItsConnectMakesItUnjudged(String),
}

impl std::fmt::Display for LinkNotCheckedYet {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::InsideAPlacedComp => {
                "the link is inside a placed stream; check each such link with `check_link`"
            }
            Self::ClosesALoopOfFunctionNodes => {
                "the link closes a loop of function nodes no `PreviousValue` node is in, which \
                 `connect` closes through a `PreviousValue` node it adds"
            }
            Self::ItsConnectMakesItUnjudged(why) => why.as_str(),
        })
    }
}

impl LinkNotCheckedYet {
    /// The refusal of `method_name` itself for a link not checked yet.
    pub(crate) fn refusing(&self, method_name: &str) -> ControlOperationRefusal {
        ControlOperationRefusal::failed(format!(
            "{method_name} failed: {self}, and such a link is not checked yet"
        ))
    }
}

/// The running graph of one loaded stream, as each link checked on it reads it.
pub(crate) struct TheRunningGraphLinksAreCheckedOn {
    comp_asset: Uuid,
    project_id: String,
    project_runtime_operations: Arc<dyn RuntimeOperations>,
    /// The directory of the stream's project, where the runtime lists one: a refusal of a port
    /// a node does not have suggests the ports its type has, as the project describes them.
    project_directory: Option<PathBuf>,
    /// The comp named, of the open project running it, whose own level links are checked on.
    comp: Option<Uuid>,
    /// The name the open project's root places that comp under.
    comp_name: Option<String>,
    /// The level links are checked on, rendered: the stream's graph, or the comp's own level.
    rendered_graph: Value,
    /// The stream's whole graph, rendered.
    rendered_graph_of_the_comp: Value,
    rendered: GraphOnTheWire,
}

/// Why links are not checked on a running graph: the stream named is not held, or the call
/// itself is refused.
pub(crate) enum NoRunningGraphToCheckLinksOn {
    /// The runtime holds no stream of the name, refused as `connect` refuses it.
    CompNotFound(GraphRequestRefusal),
    /// The call itself is refused.
    Refused(ControlOperationRefusal),
}

impl ControlOperationDispatcher {
    /// The running graph of the stream `stream` names, resolved as a graph edit resolves it, on
    /// which `method_name` checks links at `level`: a non-empty `level` refused unchecked, and
    /// a stream the runtime does not hold answered as the refusal `connect` answers for it.
    pub(crate) async fn the_running_graph_links_are_checked_on(
        &self,
        method_name: &str,
        stream: &GraphEditComp,
        level: Option<&[Uuid]>,
    ) -> Result<TheRunningGraphLinksAreCheckedOn, NoRunningGraphToCheckLinksOn> {
        let of_an_engine_error = |refusal: streamlib::sdk::error::Error| {
            NoRunningGraphToCheckLinksOn::Refused(ControlOperationRefusal::of_an_engine_error(
                method_name,
                &refusal,
            ))
        };
        if level.is_some_and(|level| !level.is_empty()) {
            return Err(NoRunningGraphToCheckLinksOn::Refused(
                LinkNotCheckedYet::InsideAPlacedComp.refusing(method_name),
            ));
        }
        let listings = self.operations_on_the_loaded_projects.list_open_projects();
        let projects_the_runtime_holds = ProjectsTheRuntimeHolds::listed_in(&listings);
        let (comp_asset, project_id, comp) = projects_the_runtime_holds
            .the_comp_or_the_comp_named(stream)
            .map_err(|runtime_words| {
                NoRunningGraphToCheckLinksOn::CompNotFound(GraphRequestRefusal::coded(
                    RefusalCodeAndPlace::coded(ControlOperationRefusalCode::CompNotFound),
                    runtime_words,
                ))
            })?;
        let project_directory = projects_the_runtime_holds
            .the_location_of(&project_id)
            .map(|location| location.project_directory.clone());
        let project_runtime_operations = self
            .operations_on_the_loaded_projects
            .runtime_operations_of_the_project_a_call_names(&project_id)
            .map_err(of_an_engine_error)?;
        let rendered_graph = project_runtime_operations
            .to_json_async()
            .await
            .map_err(of_an_engine_error)?;
        let rendered_graph_of_the_comp = rendered_graph;
        let rendered_graph = match comp {
            Some(comp) => the_own_level_of_the_comp_rendered(&rendered_graph_of_the_comp, comp),
            None => rendered_graph_of_the_comp.clone(),
        };
        let comp_name = comp.and_then(|comp| {
            rendered_graph_of_the_comp["nodes"]
                .as_array()?
                .iter()
                .find(|rendered| rendered["id"].as_str() == Some(comp.to_string().as_str()))?
                ["name"]
                .as_str()
                .map(str::to_owned)
        });
        let rendered = GraphOnTheWire::deserialize(&rendered_graph).map_err(|refusal| {
            NoRunningGraphToCheckLinksOn::Refused(ControlOperationRefusal::runtime_failed(format!(
                "{method_name} failed: the stream's graph did not read as `graph` renders \
                     one: {refusal}"
            )))
        })?;
        Ok(TheRunningGraphLinksAreCheckedOn {
            comp_asset,
            project_id,
            project_runtime_operations,
            project_directory,
            comp,
            comp_name,
            rendered_graph,
            rendered_graph_of_the_comp,
            rendered,
        })
    }

    /// What `connect` would answer for the link `request` names: the stream it names resolved
    /// as a graph edit resolves it, the link read as a transaction's `connect` reads it, and
    /// the rest judged by the engine's own judgment of a live connect. A link `connect` carries
    /// through the convert node it places answers that node. Neither the graph nor the project's
    /// history is changed, and no refusal is kept on the project's change feed.
    ///
    /// A link inside a placed stream, under a non-empty `level`, is read from the project's
    /// documents as a transaction's `connect` reads it, and judged among that level's nodes by
    /// the engine's own judgment of a link there.
    ///
    /// Each link [`LinkNotCheckedYet`] names is refused unchecked.
    pub(crate) async fn check_link(
        &self,
        CheckLinkRequest {
            comp: stream,
            level,
            source,
            target,
        }: CheckLinkRequest,
    ) -> Result<LinkCheckResult, ControlOperationRefusal> {
        let running_graph = match self
            .the_running_graph_links_are_checked_on(CheckLink::METHOD_NAME, &stream, None)
            .await
        {
            Ok(running_graph) => running_graph,
            Err(NoRunningGraphToCheckLinksOn::CompNotFound(refusal)) => {
                return Ok(LinkCheckResult::of_a_link_connect_refuses(
                    GraphTransactionRefusal::of_a_connect(None, &source, &target, refusal)
                        .into_the_refusal_on_the_wire(Connect::METHOD_NAME),
                ));
            }
            Err(NoRunningGraphToCheckLinksOn::Refused(refusal)) => return Err(refusal),
        };
        match level.filter(|level| !level.is_empty()) {
            None => running_graph.check(&source, &target),
            Some(level) => {
                running_graph
                    .check_inside_a_placed_comp(
                        &level,
                        &source,
                        &target,
                        Arc::clone(&self.project_repositories),
                    )
                    .await?
            }
        }
        .map_err(|not_checked| not_checked.refusing(CheckLink::METHOD_NAME))
    }
}

impl TheRunningGraphLinksAreCheckedOn {
    /// The stream's id.
    pub(crate) fn project_id(&self) -> &str {
        &self.project_id
    }

    /// The stream as the caller named it: the comp's asset for a comp, else the stream's id.
    fn the_comp_as_its_caller_named_it(&self) -> String {
        self.comp
            .map_or_else(|| self.project_id.clone(), |comp| comp.to_string())
    }

    /// The running graph, rendered as `graph` renders it, read once.
    pub(crate) fn rendered(&self) -> &GraphOnTheWire {
        &self.rendered
    }

    /// The placed end `held` of `held_direction`, its node by UUID, once the running graph is
    /// seen to hold its node and a port of `held_direction` its port names, under the port's
    /// current name or a name it had; otherwise refused as `connect` refuses such an end.
    pub(crate) fn the_placed_end(
        &self,
        held: &CompGraphActionLinkEnd,
        held_direction: PortDirection,
    ) -> Result<CompGraphDocumentLinkEnd, GraphRequestRefusal> {
        let node = the_node_a_connects_end_names(&held.node)?;
        let node_id = node.to_string();
        let Some(placed) = self
            .rendered
            .nodes
            .iter()
            .find(|placed| placed.id == node_id)
        else {
            return Err(GraphRequestRefusal::coded(
                RefusalCodeAndPlace {
                    refused_node: Some(held.node.clone()),
                    ..RefusalCodeAndPlace::coded(ControlOperationRefusalCode::NodeNotFound)
                },
                format!("project `{}` holds no node {node}", self.project_id),
            ));
        };
        let port_not_found = || {
            GraphRequestRefusal::coded(
                RefusalCodeAndPlace {
                    refused_node: Some(held.node.clone()),
                    refused_input: (held_direction == PortDirection::Input)
                        .then(|| held.port.clone()),
                    ..RefusalCodeAndPlace::coded(ControlOperationRefusalCode::PortNotFound)
                },
                format!(
                    "node `{}` has no {held_direction} port named '{}'",
                    placed.name, held.port
                ),
            )
        };
        let port = cast_exposed_name_to_url_safe(&held.port)
            .map_err(|_| port_not_found())?
            .into_owned();
        let port = the_current_name_of_a_port(
            port,
            held_direction,
            Some(placed.node_type.as_str().to_owned()),
            self.project_runtime_operations.as_ref(),
        );
        if !the_ports_of(&placed.ports, held_direction)
            .iter()
            .any(|placed_port| placed_port.name == port)
        {
            return Err(port_not_found());
        }
        Ok(CompGraphDocumentLinkEnd {
            node,
            port,
            member: held.member.clone(),
        })
    }

    /// What `connect` would answer for the link from `source` to `target`: read as a
    /// transaction's `connect` reads it, then judged by the engine's own judgment of a live
    /// connect, a link `connect` carries through the convert node it places answering that node.
    /// A refusal of a port a node does not have suggests the ports of the node's type, where the
    /// stream's project is listed.
    pub(crate) fn check(
        &self,
        source: &CompGraphActionLinkEnd,
        target: &CompGraphActionLinkEnd,
    ) -> Result<LinkCheckResult, LinkNotCheckedYet> {
        let refused_on_the_running_project =
            |edits: Option<WhereAnOperationEdits<'_>>, refusal: GraphRequestRefusal| {
                let refusal = match &self.comp_name {
                    Some(comp_name) => {
                        refusal.naming_each_node_of_the_comp_by_its_own_name(comp_name)
                    }
                    None => refusal,
                };
                let refusal = GraphTransactionRefusal::of_a_connect(edits, source, target, refusal);
                LinkCheckResult::of_a_link_connect_refuses(
                    match &self.project_directory {
                        Some(project_directory) => refusal
                            .suggesting_the_ports_of_the_node_type_it_names(
                                project_directory,
                                &self.rendered_graph,
                            ),
                        None => refusal,
                    }
                    .into_the_refusal_on_the_wire(Connect::METHOD_NAME),
                )
            };
        let level_as_drawn = match CompGraphDocument::from_value(self.rendered_graph.clone()) {
            Ok(level_as_drawn) => level_as_drawn,
            Err(not_read) => return Ok(refused_on_the_running_project(None, not_read.into())),
        };
        let at_its_own_level = WhereAnOperationEdits {
            project_id: &self.the_comp_as_its_caller_named_it(),
            level: &[],
            level_holds_both_link_ends: the_level_holds_both_ends_by_uuid(
                &level_as_drawn,
                source,
                target,
                &HashMap::new(),
            ),
        };
        let asked = match what_a_connect_asks_of_the_running_project(
            source.clone(),
            target.clone(),
            &self.rendered_graph,
            &level_as_drawn,
            self.project_runtime_operations.as_ref(),
        ) {
            Ok(asked) => asked,
            Err(refusal) => {
                return Ok(refused_on_the_running_project(
                    Some(at_its_own_level),
                    refusal,
                ));
            }
        };
        let link = match asked {
            WhatAConnectAsks::Link(link)
            | WhatAConnectAsks::ThroughANode {
                original_link: link,
                because: GraphTransactionNodeInsertedBecause::ConvertsPinTypes,
                ..
            } => link,
            WhatAConnectAsks::ThroughANode {
                because:
                    GraphTransactionNodeInsertedBecause::ClosesALoop
                    | GraphTransactionNodeInsertedBecause::ForAnotherReason,
                ..
            } => return Err(LinkNotCheckedYet::ClosesALoopOfFunctionNodes),
        };
        // A comp's own level is drawn inside the project's root, so the link is first drawn
        // there, as a transaction's connect stages it on the comp's document.
        if self.comp.is_some() {
            let connect =
                streamlib_project_repository::CompGraphOperation::Connect { link: link.clone() };
            if let Err(not_drawn) = level_as_drawn.clone().apply(&connect) {
                return Ok(refused_on_the_running_project(
                    Some(at_its_own_level),
                    not_drawn.into(),
                ));
            }
            if self
                .project_runtime_operations
                .the_live_graph_takes_the_operation_only_as_drawn(&connect)
            {
                return the_check_of_a_link_made(
                    WhatALiveConnectMakesOfALink::JudgesItOnlyAsItIsMade,
                );
            }
        }
        the_check_of_what_a_live_connect_makes(
            self.project_runtime_operations
                .what_a_live_connect_makes_of_the_link(&link),
            |refusal| refused_on_the_running_project(Some(at_its_own_level), refusal),
        )
    }

    /// What `connect` would answer for the link from `source` to `target` at `level`, a
    /// non-empty level of placed streams inside this stream: read from the project's documents,
    /// each as `project_repositories` holds it, as a transaction's `connect` reads it, and judged
    /// among that level's nodes by the engine's own judgment of a link there; refused itself
    /// when the read does not finish.
    async fn check_inside_a_placed_comp(
        &self,
        level: &[Uuid],
        source: &CompGraphActionLinkEnd,
        target: &CompGraphActionLinkEnd,
        project_repositories: Arc<ProjectRepositoriesOpenInThisRuntime>,
    ) -> Result<Result<LinkCheckResult, LinkNotCheckedYet>, ControlOperationRefusal> {
        let refused_as_connect_refuses =
            |edits: Option<WhereAnOperationEdits<'_>>, refusal: GraphRequestRefusal| {
                LinkCheckResult::of_a_link_connect_refuses(
                    GraphTransactionRefusal::of_a_connect(edits, source, target, refusal)
                        .into_the_refusal_on_the_wire(Connect::METHOD_NAME),
                )
            };
        let judged = {
            let (comp_asset, project_id) = (self.comp_asset, self.project_id.clone());
            let project_directory = self.project_directory.clone();
            let project_runtime_operations = Arc::clone(&self.project_runtime_operations);
            let rendered_graph = self.rendered_graph_of_the_comp.clone();
            let level: Vec<Uuid> = self.comp.into_iter().chain(level.iter().copied()).collect();
            let (source, target) = (source.clone(), target.clone());
            tokio::task::spawn_blocking(move || {
                let project_directory = project_directory.ok_or_else(|| {
                    GraphRequestRefusal::from(format!(
                        "project `{project_id}` is of no project, so no placed stream inside it is \
                         read from a document"
                    ))
                })?;
                let project_repository =
                    project_repositories.the_project_repository_at(&project_directory)?;
                Ok(a_connect_judged_inside_a_placed_comp(
                    source,
                    target,
                    comp_asset,
                    &level,
                    &rendered_graph,
                    project_runtime_operations.as_ref(),
                    &project_repository.lock(),
                ))
            })
            .await
            .map_err(ControlOperationRefusal::the_task_did_not_finish(format!(
                "{} failed: the read of the placed stream",
                CheckLink::METHOD_NAME
            )))?
        };
        let AConnectJudgedInsideAPlacedComp {
            level_holds_both_link_ends,
            made,
        } = match judged {
            Ok(judged) => judged,
            Err(refusal) => return Ok(Ok(refused_as_connect_refuses(None, refusal))),
        };
        let inside_the_placed_comp = WhereAnOperationEdits {
            project_id: &self.the_comp_as_its_caller_named_it(),
            level,
            level_holds_both_link_ends,
        };
        Ok(match made {
            Ok(Some(made)) => the_check_of_a_link_made(made),
            Ok(None) => Err(LinkNotCheckedYet::ClosesALoopOfFunctionNodes),
            Err(refusal) => Ok(refused_as_connect_refuses(
                Some(inside_the_placed_comp),
                refusal,
            )),
        })
    }

    /// What `connect` would answer for each link between `held`, a placed end of
    /// `held_direction`, and one of `node_types_ports`, in their order, once an `add_node` with
    /// no input values had placed a node of the type: judged by the engine's own judgment of a
    /// live connect, the port by what it declares, and nothing described or registered, so a
    /// type the stream has not described yet is not checked yet. A refusal names no link,
    /// since no node holds the port yet.
    pub(crate) async fn check_with_node_types_ports(
        &self,
        held: &CompGraphDocumentLinkEnd,
        held_direction: PortDirection,
        node_types_ports: &[ANodeTypesPort<'_>],
    ) -> Vec<Result<LinkCheckResult, LinkNotCheckedYet>> {
        let refused_as_connect_refuses = |refusal: GraphRequestRefusal| {
            LinkCheckResult::of_a_link_connect_refuses(
                GraphTransactionRefusal::of_the_whole_transaction(refusal)
                    .into_the_refusal_on_the_wire(Connect::METHOD_NAME),
            )
        };
        match self
            .project_runtime_operations
            .what_a_live_connect_makes_of_links_with_node_types_ports(
                held,
                held_direction,
                node_types_ports,
            )
            .await
        {
            Ok(what_each_makes) => what_each_makes
                .into_iter()
                .map(|what_it_makes| {
                    the_check_of_what_a_live_connect_makes(
                        what_it_makes,
                        refused_as_connect_refuses,
                    )
                })
                .collect(),
            Err(refusal) => {
                let refused = refused_as_connect_refuses(refusal.into());
                vec![Ok(refused); node_types_ports.len()]
            }
        }
    }
}

/// The ports of `direction` among `ports`, as `graph` renders a node's.
pub(crate) fn the_ports_of(
    ports: &GraphNodePortsOnTheWire,
    direction: PortDirection,
) -> &[GraphNodePortOnTheWire] {
    match direction {
        PortDirection::Input => &ports.inputs,
        PortDirection::Output => &ports.outputs,
    }
}

/// The check of a link of which a live connect would make `what_it_makes`, refused as
/// `refused_as_connect_refuses` answers a refusal.
fn the_check_of_what_a_live_connect_makes(
    what_it_makes: streamlib::sdk::error::Result<WhatALiveConnectMakesOfALink>,
    refused_as_connect_refuses: impl FnOnce(GraphRequestRefusal) -> LinkCheckResult,
) -> Result<LinkCheckResult, LinkNotCheckedYet> {
    match what_it_makes {
        Ok(made) => the_check_of_a_link_made(made),
        Err(refusal) => Ok(refused_as_connect_refuses(refusal.into())),
    }
}

/// The check of a link a connect would make as `made`: the verdict it judges the link by; why
/// it is not checked yet when the link is made without being judged.
fn the_check_of_a_link_made(
    made: WhatALiveConnectMakesOfALink,
) -> Result<LinkCheckResult, LinkNotCheckedYet> {
    made.the_verdict_it_judges_by()
        .map(|verdict| LinkCheckResult::of_a_link_connect_makes(verdict.as_deref()))
        .map_err(LinkNotCheckedYet::ItsConnectMakesItUnjudged)
}

/// The own level of the comp `comp` the open project's root places, out of
/// `rendered_graph_of_the_project`, the project's render: rendered as `graph` renders a graph,
/// its nodes and links those the comp's placement holds.
fn the_own_level_of_the_comp_rendered(rendered_graph_of_the_project: &Value, comp: Uuid) -> Value {
    the_own_level_of_a_comp_rendered_through(rendered_graph_of_the_project, comp, &[comp])
}

/// The own level of the comp `comp`, which the open project's root reaches through the
/// placements `level`, out of `rendered_graph_of_the_project`, the project's render: rendered as
/// `graph` renders a graph, named by the comp's asset and placement, its nodes, links, groups
/// and canvas those the last placement holds.
pub(crate) fn the_own_level_of_a_comp_rendered_through(
    rendered_graph_of_the_project: &Value,
    comp: Uuid,
    level: &[Uuid],
) -> Value {
    let mut placement: Option<&Value> = None;
    let mut holding = rendered_graph_of_the_project;
    for placing in level {
        placement = holding["nodes"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|rendered| rendered["id"].as_str() == Some(placing.to_string().as_str()));
        match placement {
            Some(found) => holding = &found["fragment"],
            None => break,
        }
    }
    let mut own_level = rendered_graph_of_the_project.clone();
    if let Some(own_level) = own_level.as_object_mut() {
        own_level.remove("project_root");
        own_level.insert("asset".to_owned(), Value::String(comp.to_string()));
        if let Some(name) = placement.and_then(|placement| placement["name"].as_str()) {
            own_level.insert("display_name".to_owned(), Value::String(name.to_owned()));
        }
        // Each reference between two of the comp's own nodes, named as the comp names them.
        let running_under = format!(
            "{}{}",
            placement
                .and_then(|placement| placement["name"].as_str())
                .and_then(|name| cast_exposed_name_to_url_safe(name).ok())
                .unwrap_or_default(),
            streamlib::sdk::graph::EXPOSED_NAME_REPLACEMENT_CHARACTER
        );
        let references: Vec<Value> = own_level
            .get("references")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|reference| {
                let node = reference["node"].as_str()?.strip_prefix(&running_under)?;
                let referenced = reference["referenced_node"]
                    .as_str()?
                    .strip_prefix(&running_under)?;
                Some(json!({ "node": node, "referenced_node": referenced }))
            })
            .collect();
        own_level.remove("references");
        if level.len() == 1 && !references.is_empty() {
            own_level.insert("references".to_owned(), Value::Array(references));
        }
        for entities in ["nodes", "links"] {
            own_level.insert(
                entities.to_owned(),
                placement
                    .map(|placement| placement["fragment"][entities].clone())
                    .filter(Value::is_array)
                    .unwrap_or_else(|| Value::Array(Vec::new())),
            );
        }
        for drawn_beside in ["groups", "studio"] {
            own_level.remove(drawn_beside);
            if let Some(drawn) = placement
                .map(|placement| &placement["fragment"][drawn_beside])
                .filter(|drawn| !drawn.is_null())
            {
                own_level.insert(drawn_beside.to_owned(), drawn.clone());
            }
        }
    }
    own_level
}
