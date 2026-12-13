// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! An `edit_pin_group`: one element of a node's pin group added, taken out, duplicated or moved,
//! made of the disconnects, connects and value sets that shift each element's links and values,
//! and the set of the group's count, all recorded by the transaction, so one undo puts every
//! element back where it was.

use streamlib::sdk::descriptors::{PIN_GROUP_MOST_SLOTS, PinGroupDescriptor, PinGroupSlotPort};
use streamlib_project_repository::PinGroupEdit;

use super::*;

impl CompGraphTransactionExecutor<'_> {
    /// Apply `request`, an `edit_pin_group`, as each disconnect, connect and value set it is
    /// made of, against the staged level; one step refused reverses those made live before it.
    pub(super) fn apply_a_pin_group_edit(
        &self,
        request: CompGraphAction,
        project_id: &str,
        staged: &mut WhatTheTransactionHasStaged<'_>,
    ) -> Result<Vec<OneGraphRequestApplied>, GraphRequestRefusal> {
        let CompGraphAction::EditPinGroup {
            comp: the_comp,
            level,
            node,
            group,
            edit,
        } = request
        else {
            return self
                .apply_one_request(request, project_id, staged)
                .map(|applied| vec![applied]);
        };
        let project_runtime_operations = staged
            .projects
            .get(project_id)
            .map(|edits| Arc::clone(&edits.project_runtime_operations))
            .ok_or_else(|| {
                GraphRequestRefusal::from(format!("project `{project_id}` is not loaded"))
            })?;
        let steps: Vec<CompGraphAction> = {
            let drawn = self
                .the_level_a_request_reaches(
                    project_id,
                    &level,
                    &staged.projects,
                    &staged.staged_graph_of_each_comp_not_running,
                    staged.project_repository,
                )?
                .the_document_as_drawn()?;
            let node_id = staged
                .node_by_label
                .get(&node)
                .copied()
                .or_else(|| Uuid::parse_str(&node).ok())
                .ok_or_else(|| GraphRequestRefusal::from(format!("no node is named `{node}`")))?;
            let held = drawn.node(node_id)?;
            let pin_groups =
                project_runtime_operations.the_pin_groups_a_node_type_declares(&held.node_type);
            let group = pin_groups
                .iter()
                .find(|declared| declared.name == group)
                .ok_or_else(|| {
                    GraphRequestRefusal::from(format!(
                        "`{}` declares no pin group `{group}`",
                        held.name
                    ))
                })?;
            the_steps_of_the_edit(&drawn, &held, group, edit)?
                .into_iter()
                .map(|step| step.into_an_action(the_comp, &level))
                .collect()
        };
        let mut applied_by_the_edit = Vec::with_capacity(steps.len());
        for step in steps {
            match self.apply_one_request(step, project_id, staged) {
                Ok(applied) => applied_by_the_edit.push(applied),
                Err(refusal) => {
                    let applied_live = applied_by_the_edit
                        .into_iter()
                        .filter_map(|applied: OneGraphRequestApplied| {
                            Some((project_id.to_owned(), applied.applied_live?))
                        })
                        .collect();
                    self.reverse_what_was_applied_live(&staged.projects, applied_live);
                    return Err(refusal);
                }
            }
        }
        Ok(applied_by_the_edit)
    }
}

/// One step an `edit_pin_group` is made of.
#[derive(Debug, Clone, PartialEq)]
enum AnEditStep {
    Disconnect(CompGraphDocumentLink),
    Connect(CompGraphDocumentLink),
    SetInputValue {
        node: Uuid,
        input: String,
        value: Option<Value>,
    },
}

impl AnEditStep {
    /// This step as a transaction's action on the project `project` at `level`.
    fn into_an_action(self, the_comp: Uuid, level: &[Uuid]) -> CompGraphAction {
        let end = |end: CompGraphDocumentLinkEnd| CompGraphActionLinkEnd {
            node: end.node.to_string(),
            port: end.port,
            member: end.member,
        };
        match self {
            Self::Disconnect(link) => CompGraphAction::Disconnect {
                comp: the_comp,
                level: level.to_vec(),
                source: end(link.source),
                target: end(link.target),
            },
            Self::Connect(link) => CompGraphAction::Connect {
                comp: the_comp,
                level: level.to_vec(),
                source: end(link.source),
                target: end(link.target),
            },
            Self::SetInputValue { node, input, value } => CompGraphAction::SetNodeInputValue {
                comp: the_comp,
                level: level.to_vec(),
                node: node.to_string(),
                input,
                member: None,
                value,
            },
        }
    }
}

/// Where each element of a group comes from after an edit, by its new index: the element it held
/// before, and whether it is a copy, which takes the links into its inputs and none out of its
/// outputs; `None` for an element added empty.
type ElementsAfterTheEdit = Vec<Option<(usize, bool)>>;

/// The elements `edit` leaves a group of `count` elements holding, refusing an element past the
/// last and a group grown past [`PIN_GROUP_MOST_SLOTS`].
fn the_elements_after(
    edit: PinGroupEdit,
    count: usize,
    group: &str,
) -> Result<ElementsAfterTheEdit, String> {
    let refuse_past_the_last = |element: usize| {
        (element >= count).then(|| {
            format!(
                "pin group `{group}` holds {count} elements, so it has no element {element}. \
                 To fix: name one from 0 to {}",
                count.saturating_sub(1)
            )
        })
    };
    let refuse_a_group_full = || {
        (count >= PIN_GROUP_MOST_SLOTS).then(|| {
            format!("pin group `{group}` already holds the most elements, {PIN_GROUP_MOST_SLOTS}")
        })
    };
    let kept = |element: usize| Some((element, false));
    match edit {
        PinGroupEdit::Add => match refuse_a_group_full() {
            Some(refusal) => Err(refusal),
            None => Ok((0..count).map(kept).chain([None]).collect()),
        },
        PinGroupEdit::Remove { element } => match refuse_past_the_last(element) {
            Some(refusal) => Err(refusal),
            None => Ok((0..count)
                .filter(|&kept_one| kept_one != element)
                .map(kept)
                .collect()),
        },
        PinGroupEdit::Duplicate { element } => {
            match refuse_past_the_last(element).or_else(refuse_a_group_full) {
                Some(refusal) => Err(refusal),
                None => {
                    let mut elements: ElementsAfterTheEdit = (0..count).map(kept).collect();
                    elements.insert(element + 1, Some((element, true)));
                    Ok(elements)
                }
            }
        }
        PinGroupEdit::Move { element, to } => {
            match refuse_past_the_last(element).or_else(|| refuse_past_the_last(to)) {
                Some(refusal) => Err(refusal),
                None => {
                    let mut elements: ElementsAfterTheEdit = (0..count).map(kept).collect();
                    let moved = elements.remove(element);
                    elements.insert(to, moved);
                    Ok(elements)
                }
            }
        }
    }
}

/// The steps `edit` is made of on `group` of `node`, as `level` holds it: each link of an element
/// that moves taken out and made again at its new index, each value of an element's inputs set
/// at its new index and taken off where none lands, and the group's count set to the elements it
/// holds after, before any value or link of a new element and after every one of an element
/// taken out.
fn the_steps_of_the_edit(
    level: &CompGraphDocument,
    node: &CompGraphDocumentNode,
    group: &PinGroupDescriptor,
    edit: PinGroupEdit,
) -> Result<Vec<AnEditStep>, GraphRequestRefusal> {
    let links = level.links_touching(node.id);
    let element_of = |end: &CompGraphDocumentLinkEnd| {
        (end.node == node.id && group.holds_the_slot_port(&end.port))
            .then(|| PinGroupSlotPort::named(&end.port).map(|port| port.slot))
            .flatten()
    };
    let count = group.the_slot_count_held(
        &node.input_values,
        links
            .iter()
            .flat_map(|link| [&link.source, &link.target])
            .filter(|end| end.node == node.id)
            .map(|end| end.port.as_str()),
    );
    let elements_after = the_elements_after(edit, count, &group.name)?;

    let at_the_element =
        |end: &CompGraphDocumentLinkEnd, element: usize| match PinGroupSlotPort::named(&end.port)
            .filter(|_| element_of(end).is_some())
        {
            Some(port) => CompGraphDocumentLinkEnd {
                port: group.slot_port_name(element, port.pin),
                ..end.clone()
            },
            None => end.clone(),
        };
    let links_of_the_group: Vec<&CompGraphDocumentLink> = links
        .iter()
        .filter(|link| element_of(&link.source).is_some() || element_of(&link.target).is_some())
        .collect();
    let links_after: Vec<CompGraphDocumentLink> = elements_after
        .iter()
        .enumerate()
        .filter_map(|(at, from)| from.map(|from| (at, from)))
        .flat_map(|(at, (from, is_a_copy))| {
            links_of_the_group
                .iter()
                .filter(move |link| {
                    element_of(&link.target) == Some(from)
                        || (!is_a_copy && element_of(&link.source) == Some(from))
                })
                .map(move |link| CompGraphDocumentLink {
                    source: if is_a_copy {
                        link.source.clone()
                    } else {
                        at_the_element(&link.source, at)
                    },
                    target: at_the_element(&link.target, at),
                })
        })
        .collect();

    let mut steps: Vec<AnEditStep> = links_of_the_group
        .iter()
        .filter(|link| !links_after.contains(link))
        .map(|link| AnEditStep::Disconnect((*link).clone()))
        .collect();
    let count_after = elements_after.len();
    let set_the_count = (node.input_values.get(&group.name) != Some(&Value::from(count_after)))
        .then(|| AnEditStep::SetInputValue {
            node: node.id,
            input: group.name.clone(),
            value: Some(Value::from(count_after)),
        });
    let (count_set_first, count_set_last) = if count_after >= count {
        (set_the_count, None)
    } else {
        (None, set_the_count)
    };
    steps.extend(count_set_first);
    for input in &group.inputs {
        for element in 0..count.max(count_after) {
            let port = group.slot_port_name(element, &input.name);
            let value_after =
                elements_after
                    .get(element)
                    .copied()
                    .flatten()
                    .and_then(|(from, _)| {
                        node.input_values
                            .get(&group.slot_port_name(from, &input.name))
                            .cloned()
                    });
            if node.input_values.get(&port) != value_after.as_ref() {
                steps.push(AnEditStep::SetInputValue {
                    node: node.id,
                    input: port,
                    value: value_after,
                });
            }
        }
    }
    steps.extend(
        links_after
            .iter()
            .filter(|link| !links_of_the_group.contains(link))
            .cloned()
            .map(AnEditStep::Connect),
    );
    steps.extend(count_set_last);
    Ok(steps)
}

#[cfg(test)]
mod tests;
