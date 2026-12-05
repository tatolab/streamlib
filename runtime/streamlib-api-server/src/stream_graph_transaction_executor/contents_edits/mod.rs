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
    /// stream of the same place in `stream_id_of_each_request`, as the `set_node_input_value`
    /// its node answers; every other request as it is. Each node is asked before the
    /// transaction takes any lock, so a node making its edit never waits on the graph.
    pub(super) fn with_each_contents_edit_made_by_its_node(
        &self,
        requests: Vec<StreamGraphAction>,
        stream_id_of_each_request: &[String],
    ) -> Result<Vec<StreamGraphAction>, GraphTransactionRefusal> {
        requests
            .into_iter()
            .zip(stream_id_of_each_request)
            .enumerate()
            .map(|(request_index, (request, stream_id))| {
                the_value_set_a_contents_edit_comes_to(request_index, request, |node, edit| {
                    self.operations_on_the_loaded_streams
                        .runtime_operations_of_the_stream_a_call_names(stream_id)?
                        .edit_the_contents_of_a_running_node(node, edit)
                })
            })
            .collect()
    }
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
    let StreamGraphAction::EditNodeContents {
        stream,
        level,
        node,
        edit,
    } = request
    else {
        return Ok(request);
    };
    let refused = |refusal: GraphRequestRefusal| {
        GraphTransactionRefusal::of_the_operation(
            request_index,
            graph_request_refusals::what_a_graph_action_names(
                &StreamGraphAction::<Uuid>::EditNodeContents {
                    stream,
                    level: level.clone(),
                    node: node.clone(),
                    edit: Map::new(),
                },
            ),
            refusal,
        )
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
    let (Some((input, value)), 1) = (input_values.into_iter().next(), inputs_answered) else {
        return Err(refused(
            format!(
                "node `{node}` answered the edit with the values of {inputs_answered} inputs, and \
                 an edit is kept in one"
            )
            .into(),
        ));
    };
    Ok(StreamGraphAction::SetNodeInputValue {
        stream,
        level,
        node,
        input,
        member: None,
        value: Some(value),
    })
}
