// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! An `edit_node_contents` made by the running node it names: the node answers the new value
//! of the input it keeps the edit in, and the transaction sets that value as a
//! `set_node_input_value`, so the edit is kept, undone and saved as any value set is. No second
//! edit channel: what reaches history and the graph document is the value set alone.

use super::*;

#[cfg(test)]
mod tests;

impl StreamGraphTransactionExecutor<'_> {
    /// `requests`, each `edit_node_contents` among them made by the running node it names on the
    /// stream of the same place in `project_id_of_each_request`, as the `set_node_input_value`
    /// its node answers; every other request as it is. Each node is asked before the
    /// transaction takes any lock, so a node making its edit never waits on the graph.
    pub(super) fn with_each_contents_edit_made_by_its_node(
        &self,
        requests: Vec<StreamGraphAction>,
        project_id_of_each_request: &[String],
    ) -> Result<Vec<StreamGraphAction>, GraphTransactionRefusal> {
        refuse_a_contents_edit_following_another_operation_on_its_node(
            &requests,
            project_id_of_each_request,
        )?;
        requests
            .into_iter()
            .zip(project_id_of_each_request)
            .enumerate()
            .map(|(request_index, (request, project_id))| {
                the_value_set_a_contents_edit_comes_to(request_index, request, |node, edit| {
                    self.operations_on_the_loaded_streams
                        .runtime_operations_of_the_stream_a_call_names(project_id)?
                        .edit_the_contents_of_a_running_node(node, edit)
                })
            })
            .collect()
    }
}

/// Refuse an `edit_node_contents` that follows another operation on its node, on the stream of
/// the same place in `project_id_of_each_request`: its node makes it from what it runs now,
/// before the transaction applies anything, so the edit's answer would undo that operation. A
/// node named by a UUID is the same node in any spelling of it.
pub(super) fn refuse_a_contents_edit_following_another_operation_on_its_node(
    requests: &[StreamGraphAction],
    project_id_of_each_request: &[String],
) -> Result<(), GraphTransactionRefusal> {
    let the_node_named_by = |node: &str| {
        Uuid::parse_str(node).map_or_else(|_| node.to_owned(), |uuid| uuid.to_string())
    };
    let mut nodes_named_before: Vec<(&str, String)> = Vec::new();
    for (request_index, (request, project_id)) in
        requests.iter().zip(project_id_of_each_request).enumerate()
    {
        let names = graph_request_refusals::what_a_graph_action_names(request);
        let Some(node) = names.node.as_deref().map(the_node_named_by) else {
            continue;
        };
        if matches!(request, StreamGraphAction::EditNodeContents { .. })
            && nodes_named_before.contains(&(project_id.as_str(), node.clone()))
        {
            return Err(GraphTransactionRefusal::of_the_operation(
                request_index,
                names,
                format!(
                    "an `edit_node_contents` is made by node `{node}` from what it runs now, \
                     before the transaction applies anything, so it cannot follow another \
                     operation on that node in the same transaction. To fix: send the edit in a \
                     transaction of its own"
                ),
            ));
        }
        nodes_named_before.push((project_id.as_str(), node));
    }
    Ok(())
}

/// `request`, the `request_index`th of its transaction, as the value set the node it names
/// answers `edit_by_the_node` with when it is an `edit_node_contents`, and as it is otherwise.
/// Refused for a node inside a placed stream or named by anything but its UUID, which no running
/// node is, for the node's refusal, and for an answer naming other than one input.
pub(super) fn the_value_set_a_contents_edit_comes_to(
    request_index: usize,
    request: StreamGraphAction,
    edit_by_the_node: impl FnOnce(
        Uuid,
        &Map<String, Value>,
    ) -> streamlib::sdk::error::Result<Map<String, Value>>,
) -> Result<StreamGraphAction, GraphTransactionRefusal> {
    let names = match &request {
        StreamGraphAction::EditNodeContents { .. } => {
            graph_request_refusals::what_a_graph_action_names(&request)
        }
        _ => return Ok(request),
    };
    let refused = |refusal: GraphRequestRefusal| {
        GraphTransactionRefusal::of_the_operation(request_index, names.clone(), refusal)
    };
    let StreamGraphAction::EditNodeContents {
        comp: stream,
        level,
        node,
        edit,
    } = request
    else {
        return Ok(request);
    };
    if !level.is_empty() {
        return Err(refused(
            "an `edit_node_contents` is made by a node of the stream's own level, which runs; a \
             node inside a placed stream is edited on its graph document. To fix: leave `level` \
             out and name the node the stream runs"
                .into(),
        ));
    }
    let Ok(node_uuid) = Uuid::parse_str(&node) else {
        return Err(refused(GraphRequestRefusal::of_a_node_not_found(
            &node,
            format!(
                "an `edit_node_contents` names the running node by the UUID `graph` lists as its \
                 `id`, and `{node}` is none"
            ),
        )));
    };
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
    Ok(StreamGraphAction::SetNodeInputValue {
        comp: stream,
        level,
        node,
        input,
        member: None,
        value: Some(value),
    })
}
