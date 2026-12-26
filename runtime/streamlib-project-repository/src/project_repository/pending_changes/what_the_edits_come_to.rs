// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What several edits in a row come to together: the nodes, links and values they leave changed.

use super::super::*;
use crate::comp_graph_document::{
    CompGraphDocumentLink, CompGraphDocumentNode, CompGraphOperation, the_input_value_after_the_set,
};

/// One input's value as the edits found it and as they leave it, `None` being no value.
#[derive(Debug, PartialEq)]
pub(super) struct ValueChanged {
    pub(super) comp: Uuid,
    pub(super) node: Uuid,
    pub(super) input: String,
    pub(super) member: Option<String>,
    pub(super) old: Option<Value>,
    pub(super) new: Option<Value>,
}

/// What the edits followed so far come to. A node, a link or a value one of them changed and a
/// later one put back is in none of the lists.
#[derive(Debug, Default)]
pub(super) struct WhatTheEditsComeTo {
    pub(super) nodes_added: Vec<(Uuid, CompGraphDocumentNode)>,
    pub(super) nodes_removed: Vec<(Uuid, CompGraphDocumentNode)>,
    pub(super) links_added: Vec<(Uuid, CompGraphDocumentLink)>,
    pub(super) links_removed: Vec<(Uuid, CompGraphDocumentLink)>,
    values: Vec<ValueChanged>,
    pub(super) other_operations: Vec<ProjectOperation>,
}

impl WhatTheEditsComeTo {
    /// Follow the next edit.
    pub(super) fn follow(&mut self, operation: &ProjectOperation) {
        let ProjectOperation::CompGraph(GraphOperationOnAComp {
            comp,
            graph_operation,
        }) = operation
        else {
            self.other_operations.push(operation.clone());
            return;
        };
        let comp = *comp;
        match graph_operation {
            CompGraphOperation::AddNode { node, links } => {
                add_unless_it_was_removed(
                    &mut self.nodes_added,
                    &mut self.nodes_removed,
                    (comp, node.clone()),
                    |(held_comp, held)| *held_comp == comp && held.id == node.id,
                );
                for link in links {
                    self.link_made(comp, link);
                }
            }
            CompGraphOperation::RemoveNode { node, links } => {
                add_unless_it_was_removed(
                    &mut self.nodes_removed,
                    &mut self.nodes_added,
                    (comp, node.clone()),
                    |(held_comp, held)| *held_comp == comp && held.id == node.id,
                );
                for link in links {
                    self.link_taken_out(comp, link);
                }
            }
            CompGraphOperation::Connect { link } => self.link_made(comp, link),
            CompGraphOperation::Disconnect { link } => self.link_taken_out(comp, link),
            CompGraphOperation::SetNodeInputValue {
                node,
                input,
                member,
                from,
                to,
            } => self.value_set(comp, *node, input, member.as_deref(), from, to),
            CompGraphOperation::SetNodeConfig { node, from, to } => {
                let inputs: BTreeSet<&String> = [from, to]
                    .into_iter()
                    .filter_map(Value::as_object)
                    .flat_map(|input_values| input_values.keys())
                    .collect();
                for input in inputs {
                    self.value_set(
                        comp,
                        *node,
                        input,
                        None,
                        &from.get(input).cloned(),
                        &to.get(input).cloned(),
                    );
                }
            }
            CompGraphOperation::RenameNode { node, to, .. } => {
                match self.a_node_added(comp, *node) {
                    Some(added) => added.name.clone_from(to),
                    None => self.other_operations.push(operation.clone()),
                }
            }
            CompGraphOperation::SetStudioFields { node, .. } => {
                if self.a_node_added(comp, *node).is_none() {
                    self.other_operations.push(operation.clone());
                }
            }
            _ => self.other_operations.push(operation.clone()),
        }
    }

    /// Each value left other than it was found, on a node that was there before the edits and
    /// still is.
    pub(super) fn values_changed(&self) -> impl Iterator<Item = &ValueChanged> {
        self.values.iter().filter(|value| {
            value.old != value.new
                && !self
                    .nodes_added
                    .iter()
                    .chain(&self.nodes_removed)
                    .any(|(comp, node)| *comp == value.comp && node.id == value.node)
        })
    }

    fn a_node_added(&mut self, comp: Uuid, node: Uuid) -> Option<&mut CompGraphDocumentNode> {
        self.nodes_added
            .iter_mut()
            .find(|(held_comp, held)| *held_comp == comp && held.id == node)
            .map(|(_, held)| held)
    }

    fn link_made(&mut self, comp: Uuid, link: &CompGraphDocumentLink) {
        let link = (comp, link.clone());
        add_unless_it_was_removed(
            &mut self.links_added,
            &mut self.links_removed,
            link.clone(),
            |held| *held == link,
        );
    }

    fn link_taken_out(&mut self, comp: Uuid, link: &CompGraphDocumentLink) {
        let link = (comp, link.clone());
        add_unless_it_was_removed(
            &mut self.links_removed,
            &mut self.links_added,
            link.clone(),
            |held| *held == link,
        );
    }

    fn value_set(
        &mut self,
        comp: Uuid,
        node: Uuid,
        input: &str,
        member: Option<&str>,
        from: &Option<Value>,
        to: &Option<Value>,
    ) {
        let is_of_the_input =
            |held: &ValueChanged| held.comp == comp && held.node == node && held.input == input;
        if let Some(held) = self
            .values
            .iter_mut()
            .find(|held| is_of_the_input(held) && held.member.as_deref() == member)
        {
            held.new.clone_from(to);
            return;
        }
        if member.is_some()
            && let Some(whole_input) = self
                .values
                .iter_mut()
                .find(|held| is_of_the_input(held) && held.member.is_none())
        {
            whole_input.new =
                the_input_value_after_the_set(whole_input.new.take(), member, to.as_ref());
            return;
        }
        let mut old = from.clone();
        if member.is_none() {
            // The input is set whole after some of its members: it was found with each of those
            // members as the first set of it found them.
            for member_set in self.values.extract_if(.., |held| is_of_the_input(held)) {
                old = the_input_value_after_the_set(
                    old,
                    member_set.member.as_deref(),
                    member_set.old.as_ref(),
                );
            }
        }
        self.values.push(ValueChanged {
            comp,
            node,
            input: input.to_owned(),
            member: member.map(str::to_owned),
            old,
            new: to.clone(),
        });
    }
}

/// Add `made` to `these`, or, where `opposite` holds what `is_it` finds, take that out instead:
/// the two edits together changed nothing.
fn add_unless_it_was_removed<Made>(
    these: &mut Vec<Made>,
    opposite: &mut Vec<Made>,
    made: Made,
    is_it: impl Fn(&Made) -> bool,
) {
    match opposite.iter().position(is_it) {
        Some(position) => {
            opposite.remove(position);
        }
        None => these.push(made),
    }
}
