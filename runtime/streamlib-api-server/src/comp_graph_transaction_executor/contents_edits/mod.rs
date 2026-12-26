// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! An `edit_node_contents` made by the running node it names: the node answers the new value
//! of the input it keeps the edit in, and the transaction sets that value as a
//! `set_node_input_value`, so the edit is kept, undone and saved as any value set is. No second
//! edit channel: what reaches history and the graph document is the value set alone.

use super::levels_a_request_reaches::{
    the_document_of_a_comp_of_the_open_project, the_level_reached,
};
use super::*;

#[cfg(test)]
mod tests;

/// The node a request of a transaction names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum NodeARequestNames {
    /// The node `node` of the document of the comp asset `comp`: one node, whichever placement of
    /// the comp a request reaches it through.
    InACompDocument { comp: Uuid, node: Uuid },
    /// A node found in no document as it stands, such as one the transaction itself adds, which
    /// no contents edit names.
    FoundInNoDocument,
}

impl CompGraphTransactionExecutor<'_> {
    /// `requests`, each `edit_node_contents` among them made by the running node it names on the
    /// comp of the same place in `project_id_of_each_request`, as the `set_node_input_value`
    /// its node answers; every other request as it is. Each node is asked before the
    /// transaction takes any lock, so a node making its edit never waits on the graph, and none
    /// is asked until every edit is known to name a node its level holds.
    pub(super) fn with_each_contents_edit_made_by_its_node(
        &self,
        requests: Vec<CompGraphAction>,
        project_id_of_each_request: &[String],
        project_locations: &HashMap<String, ProjectLocation>,
        mode: GraphEditMode,
    ) -> Result<Vec<CompGraphAction>, GraphTransactionRefusal> {
        let node_each_request_names = self.the_node_each_request_names(
            &requests,
            project_id_of_each_request,
            project_locations,
            mode,
        )?;
        refuse_a_contents_edit_following_another_operation_on_its_node(
            &requests,
            &node_each_request_names,
        )?;
        requests
            .into_iter()
            .zip(project_id_of_each_request)
            .enumerate()
            .map(|(request_index, (request, project_id))| {
                the_value_set_a_contents_edit_comes_to(request_index, request, |node, edit| {
                    self.operations_on_the_loaded_projects
                        .runtime_operations_of_the_project_a_call_names(project_id)?
                        .edit_the_contents_of_a_running_node(node, edit)
                })
            })
            .collect()
    }

    /// The node each of `requests` names, `None` for one naming none, read from the documents as
    /// they stand before the transaction. Refused for a contents edit whose level holds no such
    /// node.
    fn the_node_each_request_names(
        &self,
        requests: &[CompGraphAction],
        project_id_of_each_request: &[String],
        project_locations: &HashMap<String, ProjectLocation>,
        mode: GraphEditMode,
    ) -> Result<Vec<Option<NodeARequestNames>>, GraphTransactionRefusal> {
        let project_repository = match mode {
            GraphEditMode::Live => None,
            GraphEditMode::Commit => Some(
                self.the_one_project_the_comps_belong_to(
                    project_id_of_each_request,
                    project_locations,
                )
                .map_err(GraphTransactionRefusal::of_the_whole_transaction)?,
            ),
        };
        let project_repository_held = project_repository.as_ref().map(|held| held.lock());
        requests
            .iter()
            .zip(project_id_of_each_request)
            .enumerate()
            .map(|(request_index, (request, project_id))| {
                let names = what_a_graph_action_names(request);
                let Some(node) = names.node.clone() else {
                    return Ok(None);
                };
                match self.the_document_node_named(
                    &node,
                    request.level(),
                    project_id,
                    project_locations,
                    project_repository_held.as_deref(),
                ) {
                    Ok(found) => Ok(Some(found)),
                    Err(refusal) if matches!(request, CompGraphAction::EditNodeContents { .. }) => {
                        Err(GraphTransactionRefusal::of_the_operation(
                            request_index,
                            names,
                            refusal,
                        ))
                    }
                    Err(_) => Ok(Some(NodeARequestNames::FoundInNoDocument)),
                }
            })
            .collect()
    }

    /// The node of a comp's document that `node` names, by the UUID it is drawn under, at the
    /// level `level` of the loaded project `project_id`.
    fn the_document_node_named(
        &self,
        node: &str,
        level: &[Uuid],
        project_id: &str,
        project_locations: &HashMap<String, ProjectLocation>,
        project_repository: Option<&ProjectRepository>,
    ) -> Result<NodeARequestNames, GraphRequestRefusal> {
        let drawn = the_uuid_a_contents_edit_names(node)?;
        let project_location = project_locations
            .get(project_id)
            .ok_or_else(|| format!("project `{project_id}` is not loaded"))?;
        let project_runtime_operations = self
            .operations_on_the_loaded_projects
            .runtime_operations_of_the_project_a_call_names(project_id)?;
        let document = self
            .the_graph_document_of_a_loaded_comp_as_it_stands(
                project_repository,
                project_location,
                project_runtime_operations.as_ref(),
            )
            .map_err(|refusal| refusal.refusal)?;
        let reached = the_level_reached(
            document.clone(),
            project_location.comp_asset,
            level,
            &|placed_comp| {
                if let Some(project_repository) = project_repository {
                    return Ok(project_repository.comp_graph_document(placed_comp)?);
                }
                let live_graph = self
                    .async_runtime
                    .block_on(project_runtime_operations.to_json_async())
                    .ok();
                the_document_of_a_comp_of_the_open_project(
                    project_location,
                    &document,
                    live_graph.as_ref(),
                    placed_comp,
                )
                .ok_or_else(|| "an edit inside a placed comp is refused live".into())
            },
        )?;
        let own = reached
            .the_own_uuid_of_the_node_drawn_as(drawn)
            .map_err(|why| GraphRequestRefusal::of_a_node_not_found(node, why))?;
        Ok(NodeARequestNames::InACompDocument {
            comp: reached.comp,
            node: own,
        })
    }
}

/// The UUID `node`, a contents edit's, is; refused for a node named by anything else.
fn the_uuid_a_contents_edit_names(node: &str) -> Result<Uuid, GraphRequestRefusal> {
    Uuid::parse_str(node).map_err(|_| {
        GraphRequestRefusal::of_a_node_not_found(
            node,
            format!(
                "an `edit_node_contents` names the running node by the UUID `graph` lists as its \
                 `id`, and `{node}` is none"
            ),
        )
    })
}

/// Refuse an `edit_node_contents` that follows another operation on its node, the one of the same
/// place in `node_each_request_names`: its node makes it from what it runs now, before the
/// transaction applies anything, so the edit's answer would undo that operation. Two placements of
/// one comp hold the same nodes, so an operation through one precedes an edit through the other.
pub(super) fn refuse_a_contents_edit_following_another_operation_on_its_node(
    requests: &[CompGraphAction],
    node_each_request_names: &[Option<NodeARequestNames>],
) -> Result<(), GraphTransactionRefusal> {
    for (request_index, (request, named)) in
        requests.iter().zip(node_each_request_names).enumerate()
    {
        let CompGraphAction::EditNodeContents { node, .. } = request else {
            continue;
        };
        let named_before = node_each_request_names.iter().take(request_index);
        if named.is_some() && named_before.into_iter().any(|before| before == named) {
            return Err(GraphTransactionRefusal::of_the_operation(
                request_index,
                what_a_graph_action_names(request),
                format!(
                    "an `edit_node_contents` is made by node `{node}` from what it runs now, \
                     before the transaction applies anything, so it cannot follow another \
                     operation on that node in the same transaction, through this placement of \
                     its comp or another. To fix: send the edit in a transaction of its own"
                ),
            ));
        }
    }
    Ok(())
}

/// `request`, the `request_index`th of its transaction, as the value set the node it names
/// answers `edit_by_the_node` with when it is an `edit_node_contents`, and as it is otherwise. A
/// node at any level runs under the UUID it is drawn under, which finds it alone. Refused for a
/// node named by anything but its UUID, for the node's refusal, and for an answer naming other
/// than one input.
pub(super) fn the_value_set_a_contents_edit_comes_to(
    request_index: usize,
    request: CompGraphAction,
    edit_by_the_node: impl FnOnce(
        Uuid,
        &Map<String, Value>,
    ) -> streamlib::sdk::error::Result<Map<String, Value>>,
) -> Result<CompGraphAction, GraphTransactionRefusal> {
    let names = match &request {
        CompGraphAction::EditNodeContents { .. } => {
            graph_request_refusals::what_a_graph_action_names(&request)
        }
        _ => return Ok(request),
    };
    let refused = |refusal: GraphRequestRefusal| {
        GraphTransactionRefusal::of_the_operation(request_index, names.clone(), refusal)
    };
    let CompGraphAction::EditNodeContents {
        comp: the_comp,
        level,
        node,
        edit,
    } = request
    else {
        return Ok(request);
    };
    let node_uuid = the_uuid_a_contents_edit_names(&node).map_err(refused)?;
    let input_values =
        edit_by_the_node(node_uuid, &edit).map_err(|refusal| refused(refusal.into()))?;
    let inputs_answered = input_values.len();
    let mut answered = input_values.into_iter();
    let (Some((input, value)), None) = (answered.next(), answered.next()) else {
        return Err(refused(
            format!(
                "node `{node}` answered the edit with the values of {inputs_answered} inputs, and \
                 an edit is kept in one"
            )
            .into(),
        ));
    };
    Ok(CompGraphAction::SetNodeInputValue {
        comp: the_comp,
        level,
        node,
        input,
        member: None,
        value: Some(value),
    })
}
