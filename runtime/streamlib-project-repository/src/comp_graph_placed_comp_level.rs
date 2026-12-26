// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::HashMap;

use serde_json::{Map, Value};
use uuid::Uuid;

use crate::comp_document_upgrade::NODE_INPUT_VALUES_KEY;
use crate::comp_graph_document::{
    COMP_NODE_HELD_COMP_CONFIG_KEY, COMP_NODE_TYPE, CompGraphDocument, CompGraphOperation,
    node_name_of, node_uuid_of, uuid_placed_under,
};
use crate::comp_graph_fragment_fold::CompGraphDocumentValueAtItsPosition;
use crate::comp_graph_placed_comp_ports::{PlacedCompPortDirection, PortsAPlacedCompDeclares};

/// The level of a comp's graph a path of placed comps reaches: the graph document of the
/// comp the last placed comp on the path references, and how each of its nodes and groups
/// is drawn in the comp the path starts from, under the UUID each placement on the path gives
/// it.
#[derive(Clone, Debug)]
pub struct CompGraphLevelOfAPlacedComp {
    /// The comp asset whose document the level is; the starting comp's for an empty path.
    pub comp: Uuid,
    /// That comp's graph document, each node and group under its own UUID.
    pub document: CompGraphDocument,
    placed_comp_node_of_each_step: Vec<Uuid>,
    /// Whether the path starts at an open project's root, whose placements keep the UUIDs of
    /// the nodes and groups of the comps they place.
    starts_at_a_projects_root: bool,
}

impl CompGraphLevelOfAPlacedComp {
    /// Whether the path reached no placed comp: the level is the starting comp's own.
    pub fn is_the_projects_own_level(&self) -> bool {
        self.placed_comp_node_of_each_step.is_empty()
    }

    /// Whether the level runs as a top level does, its `GraphInput` and `GraphOutput` nodes
    /// running rather than resolved away: a comp's own level, or a comp's own level, placed
    /// by an open project's root.
    pub fn runs_as_a_top_level(&self) -> bool {
        self.placed_comp_node_of_each_step.is_empty()
            || (self.starts_at_a_projects_root && self.placed_comp_node_of_each_step.len() == 1)
    }

    /// The UUID the node or group `own` of the level's document is drawn under in the comp
    /// the path starts from.
    pub fn the_drawn_uuid_of(&self, own: Uuid) -> Uuid {
        let steps_renaming = if self.starts_at_a_projects_root {
            self.placed_comp_node_of_each_step
                .get(1..)
                .unwrap_or_default()
        } else {
            &self.placed_comp_node_of_each_step
        };
        steps_renaming
            .iter()
            .rev()
            .fold(own, |placed, placing_node| {
                uuid_placed_under(*placing_node, placed)
            })
    }

    /// The UUID the node drawn as `drawn` has in the level's document; refused when the level
    /// holds no such node.
    pub fn the_own_uuid_of_the_node_drawn_as(&self, drawn: Uuid) -> Result<Uuid, String> {
        self.document
            .node_objects()
            .filter_map(node_uuid_of)
            .find(|own| self.the_drawn_uuid_of(*own) == drawn)
            .ok_or_else(|| self.document.why_no_node_has(drawn))
    }

    /// The level's document with each node and group under the UUID it is drawn under.
    pub fn the_document_as_drawn(&self) -> Result<CompGraphDocument, String> {
        let drawn_uuid_of_each_own: HashMap<String, String> = self
            .every_node_and_group_uuid_of_the_document()
            .into_iter()
            .map(|own| (own.to_string(), self.the_drawn_uuid_of(own).to_string()))
            .collect();
        let mut drawn = self.document.to_value();
        each_node_and_group_reference_renamed(&mut drawn, &drawn_uuid_of_each_own);
        CompGraphDocument::from_value(drawn)
    }

    /// `operation_as_drawn`, made on [`Self::the_document_as_drawn`], as the operation on the
    /// level's document: each node and group it names under its own UUID.
    pub fn the_operation_on_the_document(
        &self,
        operation_as_drawn: CompGraphOperation,
    ) -> Result<CompGraphOperation, String> {
        let own_uuid_of_each_drawn: HashMap<String, String> = self
            .every_node_and_group_uuid_of_the_document()
            .into_iter()
            .map(|own| (self.the_drawn_uuid_of(own).to_string(), own.to_string()))
            .collect();
        the_operation_with_each_node_and_group_renamed(operation_as_drawn, &own_uuid_of_each_drawn)
    }

    /// `operation`, made on the level's document, as the comp the path starts from draws it:
    /// each node and group of the document before it, or of `document_after_it`, under its drawn
    /// UUID.
    pub fn the_operation_as_drawn(
        &self,
        operation: &CompGraphOperation,
        document_after_it: &CompGraphDocument,
    ) -> Result<CompGraphOperation, String> {
        let mut own_uuids = self.every_node_and_group_uuid_of_the_document();
        push_each_node_and_group_uuid_of_the_level(&document_after_it.to_value(), &mut own_uuids);
        let drawn_uuid_of_each_own: HashMap<String, String> = own_uuids
            .into_iter()
            .map(|own| (own.to_string(), self.the_drawn_uuid_of(own).to_string()))
            .collect();
        the_operation_with_each_node_and_group_renamed(operation.clone(), &drawn_uuid_of_each_own)
    }

    fn every_node_and_group_uuid_of_the_document(&self) -> Vec<Uuid> {
        let mut uuids = Vec::new();
        push_each_node_and_group_uuid_of_the_level(&self.document.to_value(), &mut uuids);
        uuids
    }
}

impl CompGraphDocument {
    /// The level the path of placed comp nodes `level` reaches from this document, the graph
    /// document of the comp asset `project`, each node on the path named by the UUID it is drawn
    /// under in this comp and `document_of_the_comp` reading the document of each comp
    /// the path places. Refused for a node that places a comp of an import, holds a graph
    /// generator's output, or is no subgraph.
    pub fn the_level_a_path_of_placed_comps_reaches(
        self,
        comp: Uuid,
        level: &[Uuid],
        document_of_the_comp: &mut dyn FnMut(Uuid) -> Result<CompGraphDocument, String>,
    ) -> Result<CompGraphLevelOfAPlacedComp, String> {
        let starts_at_a_projects_root = self.is_a_projects_root();
        let mut reached = CompGraphLevelOfAPlacedComp {
            comp,
            document: self,
            placed_comp_node_of_each_step: Vec::new(),
            starts_at_a_projects_root,
        };
        for drawn in level {
            let node_object = reached
                .document
                .node_objects()
                .find(|node_object| {
                    node_uuid_of(node_object).map(|own| reached.the_drawn_uuid_of(own))
                        == Some(*drawn)
                })
                .ok_or_else(|| reached.document.why_no_node_has(*drawn))?;
            let own = node_uuid_of(node_object).ok_or("each node holds its UUID")?;
            let placed_comp = the_project_a_node_of_the_level_places(node_object, *drawn)?;
            reached.document = document_of_the_comp(placed_comp)?;
            reached.comp = placed_comp;
            reached.placed_comp_node_of_each_step.push(own);
        }
        Ok(reached)
    }

    /// The UUID of each node of this level placing the comp asset `project` of the project.
    pub fn each_node_placing_the_project(&self, comp: Uuid) -> Vec<Uuid> {
        self.node_objects()
            .filter(|node_object| {
                node_object.get("type").and_then(Value::as_str) == Some(COMP_NODE_TYPE)
                    && node_object
                        .get(NODE_INPUT_VALUES_KEY)
                        .and_then(|config| config.get(COMP_NODE_HELD_COMP_CONFIG_KEY))
                        .is_some_and(|held_project| {
                            held_project.get("from").is_none()
                                && held_project.get("asset").and_then(Value::as_str)
                                    == Some(comp.to_string().as_str())
                        })
            })
            .filter_map(node_uuid_of)
            .collect()
    }

    /// The operation carrying each link of this level onto a port of a node placing the comp
    /// asset `placed_comp` across an edit that turned that comp's document from
    /// `placed_before` into `placed_after`: a link onto a port the edit renames carried to the
    /// new name, and one onto a port it takes away taken out, so the inverse puts it back.
    /// `None` when no link changes.
    pub fn the_links_carried_onto_the_ports_of_a_placed_comp(
        &self,
        placed_comp: Uuid,
        placed_before: &CompGraphDocument,
        placed_after: &CompGraphDocument,
    ) -> Result<Option<CompGraphOperation>, String> {
        let ports_before = PortsAPlacedCompDeclares::of(placed_before.node_objects());
        let ports_after = PortsAPlacedCompDeclares::of(placed_after.node_objects());
        let mut uuid_and_name_of_each_placing_node = Vec::new();
        for placing_node in self.each_node_placing_the_project(placed_comp) {
            uuid_and_name_of_each_placing_node
                .push((placing_node.to_string(), self.node(placing_node)?.name));
        }
        let mut port_links_taken_out = Vec::new();
        let mut port_links_put_back = Vec::new();
        let mut links_after_the_edit = 0;
        for (position, link) in self.link_values().iter().enumerate() {
            let mut link_after_the_edit = link.clone();
            let mut taken_away = false;
            for (end_key, direction) in PlacedCompPortDirection::OF_EACH_LINK_END {
                let end = &link[end_key];
                let on_a_placing_node = end["node"].as_str().is_some_and(|named| {
                    uuid_and_name_of_each_placing_node
                        .iter()
                        .any(|(uuid, name)| named == uuid || named == name)
                });
                let Some(port) = end["port"].as_str().filter(|_| on_a_placing_node) else {
                    continue;
                };
                if ports_after.declares(direction, port) {
                    continue;
                }
                match ports_before
                    .interface_node_declaring(direction, port)
                    .and_then(|interface_node| ports_after.port_of(direction, interface_node))
                {
                    Some(renamed_port) => {
                        link_after_the_edit[end_key]["port"] =
                            Value::String(renamed_port.to_owned());
                    }
                    None => taken_away = true,
                }
            }
            if taken_away {
                port_links_taken_out.push(CompGraphDocumentValueAtItsPosition {
                    position,
                    value: link.clone(),
                });
            } else {
                if link_after_the_edit != *link {
                    port_links_taken_out.push(CompGraphDocumentValueAtItsPosition {
                        position,
                        value: link.clone(),
                    });
                    port_links_put_back.push(CompGraphDocumentValueAtItsPosition {
                        position: links_after_the_edit,
                        value: link_after_the_edit,
                    });
                }
                links_after_the_edit += 1;
            }
        }
        if port_links_taken_out.is_empty() {
            return Ok(None);
        }
        Ok(Some(
            CompGraphOperation::CarryTheLinksOntoThePortsOfAPlacedComp {
                placed_comp,
                port_links_taken_out,
                port_links_put_back,
            },
        ))
    }

    pub(crate) fn carry_the_links_onto_the_ports_of_a_placed_comp(
        &mut self,
        placed_comp: Uuid,
        port_links_taken_out: &[CompGraphDocumentValueAtItsPosition],
        port_links_put_back: &[CompGraphDocumentValueAtItsPosition],
    ) -> Result<(), String> {
        let mut links = self.link_values().to_vec();
        for taken_out in port_links_taken_out.iter().rev() {
            let Some(held_at) = self.position_of_the_link_with_the_ends_of(&links, taken_out)
            else {
                return Err(format!(
                    "the graph holds no link {}, onto a port of the placed comp {placed_comp} \
                     an edit inside it takes away",
                    taken_out.value
                ));
            };
            links.remove(held_at);
        }
        for put_back in port_links_put_back {
            if put_back.position > links.len() {
                return Err(format!(
                    "the link {} onto a port of the placed comp {placed_comp} goes back at \
                     position {}, past the graph's {} links",
                    put_back.value,
                    put_back.position,
                    links.len()
                ));
            }
            links.insert(put_back.position, put_back.value.clone());
        }
        *self.link_values_mut() = links;
        Ok(())
    }

    /// Where `links` holds the link joining `taken_out`'s two ends, at its recorded position
    /// when it is still there. A graph rendered from the running comp carries each link's
    /// running `id`, which the link as recorded need not, so the link is matched by its ends.
    fn position_of_the_link_with_the_ends_of(
        &self,
        links: &[Value],
        taken_out: &CompGraphDocumentValueAtItsPosition,
    ) -> Option<usize> {
        let ends_taken_out = self.link_read_from(&taken_out.value)?;
        let joins_the_ends_taken_out =
            |held: &Value| self.link_read_from(held).as_ref() == Some(&ends_taken_out);
        if links
            .get(taken_out.position)
            .is_some_and(joins_the_ends_taken_out)
        {
            return Some(taken_out.position);
        }
        links.iter().position(joins_the_ends_taken_out)
    }
}

fn the_project_a_node_of_the_level_places(
    node_object: &Map<String, Value>,
    drawn: Uuid,
) -> Result<Uuid, String> {
    let name = node_name_of(node_object).unwrap_or_default();
    match node_object.get("type").and_then(Value::as_str) {
        Some(COMP_NODE_TYPE) => {
            let held_project = node_object
                .get(NODE_INPUT_VALUES_KEY)
                .and_then(|input_values| input_values.get(COMP_NODE_HELD_COMP_CONFIG_KEY));
            if let Some(from) = held_project.and_then(|held| held.get("from")) {
                return Err(format!(
                    "node {drawn} `{name}` places a comp of the import {from}, which is edited \
                     by opening the import's folder as a project of its own"
                ));
            }
            held_project
                .and_then(|held| held.get("asset"))
                .and_then(Value::as_str)
                .and_then(|asset| Uuid::parse_str(asset).ok())
                .ok_or_else(|| {
                    format!(
                        "node {drawn} `{name}` names no comp: its input value \
                         `{COMP_NODE_HELD_COMP_CONFIG_KEY}` holds no `asset` UUID"
                    )
                })
        }
        Some(generator) if node_object.contains_key("fragment") => Err(format!(
            "node {drawn} `{name}` holds what the graph generator `{generator}` builds, which a \
             refresh replaces; unlock it with unlock_subgraph to edit inside it"
        )),
        _ => Err(format!(
            "node {drawn} `{name}` is no subgraph, so it has no inside to edit"
        )),
    }
}

/// `operation` with each node and group it names under the UUID `renamed` gives it; a config
/// or pin value it sets is a value of its own and is left as it is.
fn the_operation_with_each_node_and_group_renamed(
    operation: CompGraphOperation,
    renamed: &HashMap<String, String>,
) -> Result<CompGraphOperation, String> {
    let renamed_uuid = |uuid: Uuid| -> Uuid {
        renamed
            .get(&uuid.to_string())
            .and_then(|new_text| Uuid::parse_str(new_text).ok())
            .unwrap_or(uuid)
    };
    match operation {
        CompGraphOperation::SetNodeConfig { node, from, to } => {
            Ok(CompGraphOperation::SetNodeConfig {
                node: renamed_uuid(node),
                from,
                to,
            })
        }
        CompGraphOperation::SetNodeInputValue {
            node,
            input,
            member,
            from,
            to,
        } => Ok(CompGraphOperation::SetNodeInputValue {
            node: renamed_uuid(node),
            input,
            member,
            from,
            to,
        }),
        operation => {
            let mut renamed_operation = serde_json::to_value(operation)
                .map_err(|not_written| format!("the operation does not write: {not_written}"))?;
            each_node_and_group_reference_renamed(&mut renamed_operation, renamed);
            serde_json::from_value(renamed_operation)
                .map_err(|not_read| format!("the operation does not read back: {not_read}"))
        }
    }
}

/// Each node and group UUID `value` names, at any depth, replaced by its value in `renamed`: a
/// node's or group's `id`, a link end's or an operation's `node`, a `group`, and each entry of a
/// `nodes` list. A node's `input_values` and `studio.metadata` are values of its own and are left
/// as they are, and so are the `config` and `pins` an older runtime recorded.
fn each_node_and_group_reference_renamed(value: &mut Value, renamed: &HashMap<String, String>) {
    let rename = |text: &mut String| {
        if let Some(new_text) = renamed.get(text.as_str()) {
            *text = new_text.clone();
        }
    };
    match value {
        Value::Object(object) => {
            for (key, entry) in object.iter_mut() {
                match (key.as_str(), entry) {
                    ("input_values" | "config" | "pins" | "metadata", _) => {}
                    ("id" | "node" | "group", Value::String(text)) => rename(text),
                    ("nodes", Value::Array(entries)) => {
                        for entry in entries {
                            match entry {
                                Value::String(text) => rename(text),
                                entry => each_node_and_group_reference_renamed(entry, renamed),
                            }
                        }
                    }
                    (_, entry) => each_node_and_group_reference_renamed(entry, renamed),
                }
            }
        }
        Value::Array(entries) => {
            for entry in entries {
                each_node_and_group_reference_renamed(entry, renamed);
            }
        }
        _ => {}
    }
}

/// The UUID of each node and group of `level`, at every level of a fragment it stores.
fn push_each_node_and_group_uuid_of_the_level(level: &Value, uuids: &mut Vec<Uuid>) {
    for node in level["nodes"].as_array().into_iter().flatten() {
        if let Some(own) = node.as_object().and_then(node_uuid_of) {
            uuids.push(own);
        }
        if let Some(fragment) = node.get("fragment") {
            push_each_node_and_group_uuid_of_the_level(fragment, uuids);
        }
    }
    for group in level["groups"].as_array().into_iter().flatten() {
        if let Some(own) = group.as_object().and_then(node_uuid_of) {
            uuids.push(own);
        }
    }
}
