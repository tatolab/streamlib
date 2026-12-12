// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Why a graph action or one of its operations was refused, and what the refused operation
//! names, as the wire carries the refusal.

use std::collections::HashMap;

use serde_json::{Map, Value, json};
use streamlib::sdk::descriptors::PinConversion;
use streamlib_control_contract::{ControlOperation, Transact};
use streamlib_project_repository::{
    ProjectRepositoryRefusal, StreamGraphAction, StreamGraphActionLinkEnd, StreamGraphDocument,
};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    ControlOperationRefusalCode, ControlOperationRefusalOnTheWire, GraphLinkEndOnTheWire,
    RefusedGraphLinkOnTheWire, SuggestedOperationCall,
};
use uuid::Uuid;

use crate::refusal_code_and_place::RefusalCodeAndPlace;

/// The node, link and field one operation of a graph action names, as its caller named them.
/// An operation on one node names it as `node`, which a refusal names over any node of its own;
/// an operation on many nodes names the node it makes of them as
/// `node_unless_the_refusal_names_one`, since a refusal naming one of the many is the more exact.
///
/// It also names the stream and the level the operation edits, by the stream id and the path of
/// placed streams, when its caller knows them, and whether that level holds, by UUID, the node
/// at each end of the link it names, so a refusal can suggest a call into them.
#[derive(Clone, Default)]
pub(crate) struct WhatAGraphOperationNames {
    pub(super) node: Option<String>,
    node_unless_the_refusal_names_one: Option<String>,
    pub(super) link: Option<RefusedGraphLinkOnTheWire>,
    field: Option<String>,
    stream: Option<String>,
    level: Vec<Uuid>,
    level_holds_both_link_ends: bool,
}

/// The stream and level an operation edits, and whether that level holds, by UUID, the node at
/// each end of the link the operation names.
#[derive(Clone, Copy)]
pub(crate) struct WhereAnOperationEdits<'stream> {
    pub(crate) stream_id: &'stream str,
    pub(crate) level: &'stream [Uuid],
    pub(crate) level_holds_both_link_ends: bool,
}

/// Whether `level` holds the node at each end, `source` and `target`, each named by its UUID and
/// neither by an `as` of `node_by_label`.
pub(crate) fn the_level_holds_both_ends_by_uuid(
    level: &StreamGraphDocument,
    source: &StreamGraphActionLinkEnd,
    target: &StreamGraphActionLinkEnd,
    node_by_label: &HashMap<String, Uuid>,
) -> bool {
    [source, target].into_iter().all(|end| {
        !node_by_label.contains_key(&end.node)
            && Uuid::parse_str(&end.node).is_ok_and(|node| level.node(node).is_ok())
    })
}

impl WhatAGraphOperationNames {
    /// What the operation names, made where `edits` says.
    pub(super) fn made_in(self, edits: WhereAnOperationEdits<'_>) -> Self {
        Self {
            stream: Some(edits.stream_id.to_owned()),
            level: edits.level.to_vec(),
            level_holds_both_link_ends: edits.level_holds_both_link_ends,
            ..self
        }
    }

    /// The `transact` that places a node of `conversion` between the two ends of the link this
    /// operation names, in its stream and level, each end by its node's UUID; `None` when it
    /// names no link or no stream, or the level does not hold the node at each end by UUID.
    fn the_transact_placing_the_conversion_on_its_link(
        &self,
        conversion: &PinConversion,
    ) -> Option<SuggestedOperationCall> {
        const CONVERSION_LABEL: &str = "conversion";
        let (stream, link) = (self.stream.as_ref()?, self.link.as_ref()?);
        if !self.level_holds_both_link_ends {
            return None;
        }
        let at_the_level = |mut operation: Value| {
            if !self.level.is_empty() {
                operation["level"] = json!(self.level);
            }
            operation
        };
        let operations = vec![
            at_the_level(json!({
                "operation": "add_node", "stream": stream,
                "type": conversion.node_type.as_str(), "as": CONVERSION_LABEL,
            })),
            at_the_level(json!({
                "operation": "connect", "stream": stream,
                "source": { "node": link.source.node, "port": link.source.port },
                "target": { "node": CONVERSION_LABEL, "port": conversion.input_port_name },
            })),
            at_the_level(json!({
                "operation": "connect", "stream": stream,
                "source": { "node": CONVERSION_LABEL, "port": conversion.output_port_name },
                "target": { "node": link.target.node, "port": link.target.port },
            })),
        ];
        streamlib_control_contract::the_suggested_call(
            Transact::METHOD_NAME,
            Map::from_iter([("operations".to_owned(), Value::Array(operations))]),
        )
    }
}

/// The link from `source` to `target` an action on a link names, as its caller named it.
fn what_a_link_action_names(
    source: &StreamGraphActionLinkEnd,
    target: &StreamGraphActionLinkEnd,
) -> WhatAGraphOperationNames {
    WhatAGraphOperationNames {
        link: Some(RefusedGraphLinkOnTheWire {
            source: GraphLinkEndOnTheWire {
                node: source.node.clone(),
                port: source.port.clone(),
                member: source.member.clone(),
            },
            target: GraphLinkEndOnTheWire {
                node: target.node.clone(),
                port: target.port.clone(),
                member: target.member.clone(),
            },
        }),
        ..WhatAGraphOperationNames::default()
    }
}

/// The node, link and field `action` names, as its caller named them.
pub(super) fn what_a_graph_action_names<Stream>(
    action: &StreamGraphAction<Stream>,
) -> WhatAGraphOperationNames {
    let names_a_node = |node: &str| WhatAGraphOperationNames {
        node: Some(node.to_owned()),
        ..WhatAGraphOperationNames::default()
    };
    match action {
        StreamGraphAction::RemoveNode { node, .. }
        | StreamGraphAction::EditNodeContents { node, .. }
        | StreamGraphAction::RenameNode { node, .. }
        | StreamGraphAction::SetStudioFields { node, .. } => names_a_node(node),
        StreamGraphAction::EditPinGroup { node, group, .. } => WhatAGraphOperationNames {
            field: Some(group.clone()),
            ..names_a_node(node)
        },
        StreamGraphAction::SetNodeInputValue { node, input, .. } => WhatAGraphOperationNames {
            field: Some(input.clone()),
            ..names_a_node(node)
        },
        StreamGraphAction::Connect { source, target, .. }
        | StreamGraphAction::Disconnect { source, target, .. } => {
            what_a_link_action_names(source, target)
        }
        StreamGraphAction::AddNode { label, name, .. }
        | StreamGraphAction::ImportGraphGenerator { label, name, .. }
        | StreamGraphAction::UseDependencyStream { label, name, .. } => WhatAGraphOperationNames {
            node: label.clone().or_else(|| name.clone()),
            ..WhatAGraphOperationNames::default()
        },
        StreamGraphAction::CollapseSelectionIntoSubgraph { label, name, .. } => {
            WhatAGraphOperationNames {
                node_unless_the_refusal_names_one: label.clone().or_else(|| Some(name.clone())),
                ..WhatAGraphOperationNames::default()
            }
        }
        StreamGraphAction::UnlockSubgraph { fragment, .. } => names_a_node(fragment),
        StreamGraphAction::AddGroup { .. }
        | StreamGraphAction::SetGroupFields { .. }
        | StreamGraphAction::RemoveGroup { .. }
        | StreamGraphAction::AddNote { .. }
        | StreamGraphAction::SetNoteFields { .. }
        | StreamGraphAction::RemoveNote { .. } => WhatAGraphOperationNames::default(),
    }
}

/// Why one graph action was refused: its code and the place it names, the runtime's own words,
/// and the JSON pointer, into the action's own params, of the value refused.
#[derive(Debug)]
pub(crate) struct GraphRequestRefusal {
    pub(super) code_and_place: Box<RefusalCodeAndPlace>,
    runtime_words: String,
    refused_params_pointer: Option<String>,
}

impl GraphRequestRefusal {
    /// This refusal of an edit inside the comp the open project's root places under
    /// `comp_name`, each node it names by the name it runs under in the project, `<comp>/<name>`
    /// or its cast, named by its own name in the comp instead.
    pub(crate) fn naming_each_node_of_the_comp_by_its_own_name(mut self, comp_name: &str) -> Self {
        let separator =
            streamlib::sdk::graph::graph_fragment_flattening::GRAPH_FRAGMENT_NODE_PATH_SEPARATOR;
        let mut running_name_prefixes = vec![format!("{comp_name}{separator}")];
        if let Ok(cast) = streamlib::sdk::graph::cast_exposed_name_to_url_safe(comp_name) {
            running_name_prefixes.push(format!(
                "{cast}{}",
                streamlib::sdk::graph::EXPOSED_NAME_REPLACEMENT_CHARACTER
            ));
        }
        for prefix in &running_name_prefixes {
            self.runtime_words = self.runtime_words.replace(&format!("`{prefix}"), "`");
            if let Some(own_name) = self
                .code_and_place
                .refused_node
                .as_deref()
                .and_then(|node| node.strip_prefix(prefix.as_str()))
            {
                self.code_and_place.refused_node = Some(own_name.to_owned());
            }
        }
        self
    }

    /// The runtime's own words of why the action was refused.
    pub(super) fn runtime_words(&self) -> &str {
        &self.runtime_words
    }

    /// A refusal coded and placed by `code_and_place`, in `runtime_words`.
    pub(crate) fn coded(code_and_place: RefusalCodeAndPlace, runtime_words: String) -> Self {
        Self {
            code_and_place: Box::new(code_and_place),
            runtime_words,
            refused_params_pointer: None,
        }
    }

    /// A refusal of a value set on an input, coded by `refusal`; the value is at
    /// `refused_params_pointer` in the action's params, when a caller sent it there.
    pub(super) fn of_an_input_value(
        refusal: streamlib::sdk::graph::input_values::InputValueRefusal,
        refused_params_pointer: Option<String>,
    ) -> Self {
        use streamlib::sdk::graph::input_values::InputValueRefusalCode;
        Self {
            refused_params_pointer,
            ..Self::coded(
                RefusalCodeAndPlace::coded(match refusal.code {
                    InputValueRefusalCode::PortNotFound => {
                        ControlOperationRefusalCode::PortNotFound
                    }
                    InputValueRefusalCode::InputTakesNoValue => {
                        ControlOperationRefusalCode::InputTakesNoValue
                    }
                    InputValueRefusalCode::InputValueNotValid => {
                        ControlOperationRefusalCode::InputValueNotValid
                    }
                }),
                refusal.words,
            )
        }
    }

    /// The refusal of a node `node` the action names that its stream does not hold, in the
    /// runtime's words `why_no_node_is_it`.
    pub(super) fn of_a_node_not_found(node: &str, why_no_node_is_it: String) -> Self {
        Self::coded(
            RefusalCodeAndPlace {
                refused_node: Some(node.to_owned()),
                ..RefusalCodeAndPlace::coded(ControlOperationRefusalCode::NodeNotFound)
            },
            why_no_node_is_it,
        )
    }

    /// This refusal's words, for a project repository call that takes a reader answering words;
    /// the refusal itself is kept in `kept`, so the call's refusal reads back typed.
    pub(super) fn words_kept_in(self, kept: &std::cell::RefCell<Option<Self>>) -> String {
        let runtime_words = self.runtime_words.clone();
        *kept.borrow_mut() = Some(self);
        runtime_words
    }

    /// The refusal of a project repository call that answered `why`: the one its reader kept in
    /// `kept`, when it kept one.
    pub(super) fn kept_in_or(kept: &std::cell::RefCell<Option<Self>>, why: String) -> Self {
        kept.take().unwrap_or_else(|| why.into())
    }
}

impl From<String> for GraphRequestRefusal {
    fn from(runtime_words: String) -> Self {
        Self::coded(
            RefusalCodeAndPlace::coded(ControlOperationRefusalCode::Refused),
            runtime_words,
        )
    }
}

impl From<streamlib_project_repository::NodeNotRead> for GraphRequestRefusal {
    fn from(not_read: streamlib_project_repository::NodeNotRead) -> Self {
        match not_read {
            streamlib_project_repository::NodeNotRead::NoSuchNode(why) => Self::coded(
                RefusalCodeAndPlace::coded(ControlOperationRefusalCode::NodeNotFound),
                why,
            ),
            streamlib_project_repository::NodeNotRead::DoesNotRead(why) => why.into(),
        }
    }
}

impl From<&str> for GraphRequestRefusal {
    fn from(runtime_words: &str) -> Self {
        runtime_words.to_owned().into()
    }
}

impl From<streamlib::sdk::error::Error> for GraphRequestRefusal {
    fn from(refusal: streamlib::sdk::error::Error) -> Self {
        Self::coded(
            RefusalCodeAndPlace::of_an_engine_error(&refusal),
            refusal.to_string(),
        )
    }
}

impl From<ProjectRepositoryRefusal> for GraphRequestRefusal {
    fn from(refusal: ProjectRepositoryRefusal) -> Self {
        Self::coded(
            RefusalCodeAndPlace::of_a_project_repository_refusal(&refusal),
            refusal.to_string(),
        )
    }
}

/// Why a graph action was refused, in the runtime's own words, and which of its operations
/// was refused when one was.
pub(crate) struct GraphTransactionRefusal {
    pub(super) refused_operation_index: Option<usize>,
    pub(super) what_the_refused_operation_names: Box<WhatAGraphOperationNames>,
    pub(super) refusal: GraphRequestRefusal,
    /// The call a refusal suggests in place of the one refused, set where the refusal is
    /// answered; the conversion a refusal of a link names to place suggests its own otherwise.
    pub(super) suggested_call: Option<Box<SuggestedOperationCall>>,
}

impl GraphTransactionRefusal {
    pub(super) fn of_the_operation(
        refused_operation_index: usize,
        what_the_refused_operation_names: WhatAGraphOperationNames,
        refusal: impl Into<GraphRequestRefusal>,
    ) -> Self {
        Self {
            refused_operation_index: Some(refused_operation_index),
            what_the_refused_operation_names: Box::new(what_the_refused_operation_names),
            refusal: refusal.into(),
            suggested_call: None,
        }
    }

    /// The refusal of a `connect` from `source` to `target`, its one operation, as its caller
    /// named the link, made where `edits` says when it is known.
    pub(crate) fn of_a_connect(
        edits: Option<WhereAnOperationEdits<'_>>,
        source: &StreamGraphActionLinkEnd,
        target: &StreamGraphActionLinkEnd,
        refusal: GraphRequestRefusal,
    ) -> Self {
        let what_the_connect_names = what_a_link_action_names(source, target);
        let what_the_connect_names = match edits {
            Some(edits) => what_the_connect_names.made_in(edits),
            None => what_the_connect_names,
        };
        Self::of_the_operation(0, what_the_connect_names, refusal)
    }

    /// This refusal of the whole transaction as the refusal of its one operation, the one at
    /// `refused_operation_index` naming `what_it_names`, inside the comp `comp_name` when it
    /// edits one; a refusal that already names its operation is left as it is.
    pub(super) fn as_the_refusal_of_its_one_operation(
        self,
        refused_operation_index: usize,
        what_it_names: WhatAGraphOperationNames,
        comp_name: Option<&str>,
    ) -> Self {
        if self.refused_operation_index.is_some() {
            return self;
        }
        let refusal = match comp_name {
            Some(comp_name) => self
                .refusal
                .naming_each_node_of_the_comp_by_its_own_name(comp_name),
            None => self.refusal,
        };
        Self {
            suggested_call: self.suggested_call,
            ..Self::of_the_operation(refused_operation_index, what_it_names, refusal)
        }
    }

    pub(crate) fn of_the_whole_transaction(refusal: impl Into<GraphRequestRefusal>) -> Self {
        Self {
            refused_operation_index: None,
            what_the_refused_operation_names: Box::default(),
            refusal: refusal.into(),
            suggested_call: None,
        }
    }

    /// The refusal of the action the tool `tool_name` was sent, as the wire carries it: the
    /// node as the refused operation's caller named it, else as the refusal names it, else the
    /// node an operation on many nodes makes of them; the input the refusal names, else the one
    /// the operation names; and the link the operation names.
    pub(crate) fn into_the_refusal_on_the_wire(
        self,
        tool_name: &str,
    ) -> ControlOperationRefusalOnTheWire {
        let what_the_refused_operation_names = *self.what_the_refused_operation_names;
        let GraphRequestRefusal {
            code_and_place,
            runtime_words,
            refused_params_pointer,
        } = self.refusal;
        let mut code_and_place = *code_and_place;
        let conversion_to_place = code_and_place.conversion_to_place.take();
        let suggested_call = self.suggested_call.map(|suggested| *suggested).or_else(|| {
            what_the_refused_operation_names
                .the_transact_placing_the_conversion_on_its_link(conversion_to_place.as_deref()?)
        });
        let refused_params_pointer = match (refused_params_pointer, self.refused_operation_index) {
            (Some(pointer), Some(index)) if tool_name == Transact::METHOD_NAME => {
                Some(format!("/operations/{index}{pointer}"))
            }
            (pointer, _) => pointer,
        };
        let the_links_target_as_its_caller_named_it = what_the_refused_operation_names
            .link
            .as_ref()
            .filter(|_| {
                matches!(
                    code_and_place.refusal_code,
                    ControlOperationRefusalCode::InputTakesNoWire
                        | ControlOperationRefusalCode::LinkStreamsIntoAValueOnlyInput
                )
            })
            .map(|link| link.target.node.clone());
        code_and_place.refused_node = what_the_refused_operation_names
            .node
            .or(the_links_target_as_its_caller_named_it)
            .or(code_and_place.refused_node)
            .or(what_the_refused_operation_names.node_unless_the_refusal_names_one);
        code_and_place.refused_input = code_and_place
            .refused_input
            .or(what_the_refused_operation_names.field);
        ControlOperationRefusalOnTheWire {
            refused_operation_index: self.refused_operation_index,
            refused_link: what_the_refused_operation_names.link.map(Box::new),
            refused_params_pointer,
            suggested_call,
            ..code_and_place.on_the_refusal_of(tool_name, runtime_words)
        }
    }
}

impl From<ProjectRepositoryRefusal> for GraphTransactionRefusal {
    fn from(refusal: ProjectRepositoryRefusal) -> Self {
        Self::of_the_whole_transaction(refusal)
    }
}
