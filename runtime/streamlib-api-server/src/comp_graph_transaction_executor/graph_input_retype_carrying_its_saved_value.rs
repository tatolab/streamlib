// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A `set_node_input_value` that chooses another `pin_type` for a node whose value that setting
//! types, a top-level `GraphInput` or a `Constant` on any level, saving a value carries that
//! value into the new type in the same transaction, as three value sets it records: the saved
//! value taken off, the type set, and the value the one conversion fitting the two types casts,
//! held within a `GraphInput`'s `range`, set again. With no such cast the value gives way to the
//! new type's default, which is no saved value, and the answer says why. One undo puts back both
//! the type and the value.
//!
//! A module's conversion casts by running its body in the project's interpreter, so each cast a
//! transaction asks for is worked out before the transaction takes the project's lock or opens
//! a comp's edit batch, from the documents as they stand then; the transaction takes the cast
//! worked out for the value and types it finds. One they no longer match, as when an earlier
//! change in the same transaction touched the Input, runs no module's conversion: it is worked
//! out by the casts that start no process, and a module's says why it did not run. A retype
//! inside a placed comp is worked out under the lock alone, so a module's conversion does not
//! run for it either.

use streamlib::sdk::descriptors::{
    PinConversion, PinConversionSavedValueCast, PinNumberRange, PinType, SavedValueRetyped,
    the_saved_value_retyped,
};
use streamlib::sdk::graph::graph_interface_resolution::{
    GRAPH_INPUT_VALUE_FORMER_NAME, GRAPH_INTERFACE_PIN_TYPE_SETTING,
    the_range_a_graph_input_config_declares,
};
use streamlib::sdk::nodes::the_pin_type_a_constant_holds_by_default;
use streamlib_project_repository::{
    CONSTANT_NODE_TYPE, CompGraphDocument, CompGraphDocumentNode, GRAPH_INPUT_NODE_TYPE,
    GRAPH_INTERFACE_VALUE_PORT_NAME,
};

use serde::Deserialize;

use super::*;

/// The saved value a retype carries: the comp asset, level and node the request names, the
/// input the value is saved under, and what the answer names of it, among it the value it saves
/// next.
struct SavedValueARetypeCarries {
    the_comp: Uuid,
    level: Vec<Uuid>,
    node: String,
    held_under: &'static str,
    answered: GraphTransactionSavedValueRetyped,
}

/// What a retype carries: the value it saves, the type it is of, the type
/// chosen and a `GraphInput`'s range. A retype worked out before the edit is taken for one that
/// carries the same.
#[derive(Clone, PartialEq)]
struct WhatARetypeCarries {
    saved: Value,
    from: PinType,
    into: PinType,
    range: Option<PinNumberRange>,
}

/// A retype of a node saving a value: the input the value is saved under, and what it
/// carries.
struct RetypeOfASavedValue {
    held_under: &'static str,
    carried: WhatARetypeCarries,
}

/// One retype worked out before the edit: what it carried then, and what became of its value.
struct ASavedValueRetypeWorkedOut {
    carried: WhatARetypeCarries,
    retyped: SavedValueRetyped,
}

/// What became of each saved value a transaction retypes, worked out before it took any lock,
/// by the comp asset and node: the first retype of each node the transaction names, found in
/// the documents as they stood then.
#[derive(Default)]
pub(super) struct SavedValueRetypesWorkedOutBeforeTheEdit {
    by_project_and_node: HashMap<(Uuid, Uuid), ASavedValueRetypeWorkedOut>,
}

impl SavedValueRetypesWorkedOutBeforeTheEdit {
    /// What became of the retype of `node` in the stream asset `stream` carrying `carried`, if
    /// one carrying the same was worked out.
    fn of(
        &self,
        the_comp: Uuid,
        node: Uuid,
        carried: &WhatARetypeCarries,
    ) -> Option<SavedValueRetyped> {
        self.by_project_and_node
            .get(&(the_comp, node))
            .filter(|worked_out| worked_out.carried == *carried)
            .map(|worked_out| worked_out.retyped.clone())
    }
}

/// Why a retype the transaction found carrying other than what was worked out before the edit
/// runs no module's conversion: the edit holds the project's lock.
const AN_EARLIER_CHANGE_IN_THE_TRANSACTION_TOUCHED_THE_INPUT: &str = "an earlier change in the same transaction touched this Input, so its cast was not worked \
     out before the transaction took the project's lock, and a module's conversion does not run \
     under it";

/// The comp asset, level, node and chosen type of `request` when it sets `pin_type` on a node;
/// `None` for any other request.
fn what_a_retype_names(request: &CompGraphAction) -> Option<(Uuid, &[Uuid], &str, &Value)> {
    let CompGraphAction::SetNodeInputValue {
        comp: the_comp,
        level,
        node,
        input,
        member: None,
        value: Some(chosen),
    } = request
    else {
        return None;
    };
    (input == GRAPH_INTERFACE_PIN_TYPE_SETTING).then_some((
        *the_comp,
        level.as_slice(),
        node.as_str(),
        chosen,
    ))
}

/// The retype of the value `retyped`, on a comp's own level when `on_the_top_level`, saves into
/// `chosen`: `None` unless `retyped` is a top-level `GraphInput` or a `Constant` saving a value
/// of another type than `chosen`. A `Constant` choosing no type holds a Float, and has no range.
fn the_retype_of_what_a_node_saves(
    retyped: &CompGraphDocumentNode,
    on_the_top_level: bool,
    chosen: &Value,
) -> Option<RetypeOfASavedValue> {
    let pin_type_of = |value: &Value| PinType::deserialize(value).ok();
    let held = retyped.input_values.get(GRAPH_INTERFACE_PIN_TYPE_SETTING);
    let (from, range) = match retyped.node_type.as_str() {
        GRAPH_INPUT_NODE_TYPE if on_the_top_level => (
            pin_type_of(held?)?,
            the_range_a_graph_input_config_declares(Some(&Value::Object(
                retyped.input_values.clone(),
            ))),
        ),
        CONSTANT_NODE_TYPE => (
            held.map_or_else(
                || Some(the_pin_type_a_constant_holds_by_default()),
                pin_type_of,
            )?,
            None,
        ),
        _ => return None,
    };
    let (held_under, saved) = [
        GRAPH_INTERFACE_VALUE_PORT_NAME,
        GRAPH_INPUT_VALUE_FORMER_NAME,
    ]
    .into_iter()
    .find_map(|key| {
        retyped
            .input_values
            .get(key)
            .filter(|saved| !saved.is_null())
            .map(|saved| (key, saved.clone()))
    })?;
    let into = pin_type_of(chosen)?;
    if from == into {
        return None;
    }
    Some(RetypeOfASavedValue {
        held_under,
        carried: WhatARetypeCarries {
            saved,
            from,
            into,
            range,
        },
    })
}

/// `conversions` with each cast that starts a process, a module's, in place of one that does
/// not run, saying why: an earlier change in the same transaction touched the Input.
fn with_no_cast_that_starts_a_process(conversions: Vec<PinConversion>) -> Vec<PinConversion> {
    conversions
        .into_iter()
        .map(|mut conversion| {
            if conversion
                .saved_value_cast
                .as_ref()
                .is_some_and(PinConversionSavedValueCast::starts_a_process)
            {
                conversion.saved_value_cast = Some(PinConversionSavedValueCast::that_does_not_run(
                    AN_EARLIER_CHANGE_IN_THE_TRANSACTION_TOUCHED_THE_INPUT,
                ));
            }
            conversion
        })
        .collect()
}

/// What becomes of the value `carried` names by `conversions`.
fn what_becomes_of_the_saved_value(
    carried: &WhatARetypeCarries,
    conversions: &[PinConversion],
) -> SavedValueRetyped {
    the_saved_value_retyped(
        &carried.saved,
        &carried.from,
        &carried.into,
        carried.range.as_ref(),
        conversions,
    )
}

impl CompGraphTransactionExecutor<'_> {
    /// What becomes of each saved value `requests_and_the_project_id_each_names` retype, worked
    /// out against the documents as they stand: read under `project_repository`'s lock, taken
    /// only while they are read, or from each comp's live graph when there is none. A
    /// retype whose node or document cannot be read now, or inside a placed comp, is left for
    /// the transaction.
    pub(super) fn the_saved_value_retypes_worked_out_before_the_edit(
        &self,
        requests_and_the_project_id_each_names: &[(CompGraphAction, String)],
        project_locations: &HashMap<String, ProjectLocation>,
        project_repository: Option<
            &streamlib_project_repository::ProjectRepositoryOneWriterAtATime,
        >,
    ) -> SavedValueRetypesWorkedOutBeforeTheEdit {
        // A retype on a comp's own level, or on a comp's own level, whose document is the
        // comp's, as the project's root places it.
        let retypes: Vec<(&str, Uuid, Option<Uuid>, &str, &Value)> =
            requests_and_the_project_id_each_names
                .iter()
                .filter_map(|(request, project_id)| {
                    let (the_comp, level, node, chosen) = what_a_retype_names(request)?;
                    match level {
                        [] => Some((project_id.as_str(), the_comp, None, node, chosen)),
                        [comp] => Some((project_id.as_str(), the_comp, Some(*comp), node, chosen)),
                        _ => None,
                    }
                })
                .collect();
        if retypes.is_empty() {
            return SavedValueRetypesWorkedOutBeforeTheEdit::default();
        }
        let mut documents: HashMap<(&str, Option<Uuid>), Option<CompGraphDocument>> =
            HashMap::new();
        {
            let project_repository_held = project_repository.map(|held| held.lock());
            for (project_id, _, comp, ..) in &retypes {
                documents
                    .entry((project_id, *comp))
                    .or_insert_with(|| match comp {
                        Some(comp) => project_repository_held
                            .as_deref()?
                            .comp_graph_document(*comp)
                            .ok(),
                        None => {
                            let project_runtime_operations = self
                                .operations_on_the_loaded_projects
                                .runtime_operations_of_the_project_a_call_names(project_id)
                                .ok()?;
                            self.the_comp_graph_document_as_it_stands(
                                project_repository_held.as_deref(),
                                project_locations.get(*project_id)?.comp_asset,
                                project_runtime_operations.as_ref(),
                            )
                            .ok()
                        }
                    });
            }
        }
        let mut worked_out = SavedValueRetypesWorkedOutBeforeTheEdit::default();
        for (project_id, the_comp, comp, node, chosen) in retypes {
            let Ok(node) = Uuid::parse_str(node) else {
                continue;
            };
            // Only a node's first retype is kept, so a later one runs no cast.
            if worked_out
                .by_project_and_node
                .contains_key(&(the_comp, node))
            {
                continue;
            }
            let Some(retype) = documents
                .get(&(project_id, comp))
                .and_then(Option::as_ref)
                .and_then(|document| document.node(node).ok())
                .and_then(|retyped| the_retype_of_what_a_node_saves(&retyped, true, chosen))
            else {
                continue;
            };
            let Ok(conversions) = self
                .operations_on_the_loaded_projects
                .pin_conversions_of_the_comp_a_call_names(project_id)
            else {
                continue;
            };
            let retyped = what_becomes_of_the_saved_value(&retype.carried, &conversions);
            worked_out.by_project_and_node.insert(
                (the_comp, node),
                ASavedValueRetypeWorkedOut {
                    carried: retype.carried,
                    retyped,
                },
            );
        }
        worked_out
    }

    /// Apply `request` as [`Self::apply_one_request`] does; when it chooses another `pin_type`
    /// for a node whose value that setting types, saving a value its new type is not to keep as it
    /// is, carry
    /// that value into the new type first, as the value sets this module names. One refused
    /// reverses those made live before it.
    pub(super) fn apply_a_set_carrying_a_retyped_saved_value(
        &self,
        request: CompGraphAction,
        project_id: &str,
        staged: &mut WhatTheTransactionHasStaged<'_>,
    ) -> Result<Vec<OneGraphRequestApplied>, GraphRequestRefusal> {
        let Some(carried) = self.the_saved_value_a_retype_carries(&request, project_id, staged)
        else {
            return self
                .apply_one_request(request, project_id, staged)
                .map(|applied| vec![applied]);
        };
        let set = |input: &str, value: Option<Value>| CompGraphAction::SetNodeInputValue {
            comp: carried.the_comp,
            level: carried.level.clone(),
            node: carried.node.clone(),
            input: input.to_owned(),
            member: None,
            value,
        };
        let mut sets: Vec<(&str, CompGraphAction)> = vec![
            (carried.held_under, set(carried.held_under, None)),
            (GRAPH_INTERFACE_PIN_TYPE_SETTING, request),
        ];
        if let Some(value) = &carried.answered.value {
            sets.push((
                GRAPH_INTERFACE_VALUE_PORT_NAME,
                set(GRAPH_INTERFACE_VALUE_PORT_NAME, Some(value.clone())),
            ));
        }
        let mut applied_by_the_retype: Vec<OneGraphRequestApplied> = Vec::with_capacity(sets.len());
        for (input_set, one_set) in sets {
            match self.apply_one_request(one_set, project_id, staged) {
                Ok(applied) => applied_by_the_retype.push(applied),
                Err(refusal) => {
                    tracing::warn!(
                        the_comp = %project_id,
                        node = %carried.node,
                        input = %input_set,
                        refusal = %refusal.runtime_words(),
                        "a value set carrying a retyped node's saved value was refused, \
                         and the retype is reversed"
                    );
                    let applied_live = applied_by_the_retype
                        .into_iter()
                        .filter_map(|applied| Some((project_id.to_owned(), applied.applied_live?)))
                        .collect();
                    self.reverse_what_was_applied_live(&staged.projects, applied_live);
                    return Err(refusal);
                }
            }
        }
        if let Some(last) = applied_by_the_retype.last_mut() {
            last.saved_value_retyped = Some(carried.answered);
        }
        Ok(applied_by_the_retype)
    }

    /// The saved value `request` carries into another type: `None` unless it sets a `pin_type`
    /// other than the one held on a top-level `GraphInput` or a `Constant` the transaction has
    /// staged, which
    /// saves a value its new type is not to keep as it is, and the project's conversions are read,
    /// so a request whose carry cannot be worked out is applied as it is sent. What becomes of
    /// the value is the one worked out before the edit for the retype found here; when none
    /// was, it is worked out now by every conversion that casts without starting a process.
    fn the_saved_value_a_retype_carries(
        &self,
        request: &CompGraphAction,
        project_id: &str,
        staged: &WhatTheTransactionHasStaged<'_>,
    ) -> Option<SavedValueARetypeCarries> {
        let (the_comp, level, node, chosen) = what_a_retype_names(request)?;
        let node_uuid = staged
            .node_by_label
            .get(node)
            .copied()
            .or_else(|| Uuid::parse_str(node).ok())?;
        let reached = self
            .the_level_a_request_reaches(
                project_id,
                level,
                &staged.projects,
                &staged.staged_graph_of_each_comp_not_running,
                staged.project_repository,
            )
            .ok()?;
        let retyped = reached.the_document_as_drawn().ok()?.node(node_uuid).ok()?;
        let retype =
            the_retype_of_what_a_node_saves(&retyped, reached.runs_as_a_top_level(), chosen)?;
        let what_became_of_it = match staged.saved_value_retypes_worked_out_before_the_edit.of(
            the_comp,
            node_uuid,
            &retype.carried,
        ) {
            Some(worked_out) => worked_out,
            None => what_becomes_of_the_saved_value(
                &retype.carried,
                &with_no_cast_that_starts_a_process(
                    self.operations_on_the_loaded_projects
                        .pin_conversions_of_the_comp_a_call_names(project_id)
                        .ok()?
                        .to_vec(),
                ),
            ),
        };
        let answered = |value: Option<Value>| GraphTransactionSavedValueRetyped {
            project_id: project_id.to_owned(),
            node: node_uuid.to_string(),
            value_before: retype.carried.saved.clone(),
            value,
            cast_by: None,
            default_because: None,
            conversions_that_fit: Vec::new(),
        };
        let answered = match what_became_of_it {
            SavedValueRetyped::TakenAsItIs => return None,
            SavedValueRetyped::CastBy { conversion, value } => GraphTransactionSavedValueRetyped {
                cast_by: Some(conversion.to_string()),
                ..answered(Some(value))
            },
            SavedValueRetyped::TakesTheDefault(why) => GraphTransactionSavedValueRetyped {
                default_because: Some(why.to_string()),
                conversions_that_fit: why
                    .conversions_that_fit()
                    .iter()
                    .map(ToString::to_string)
                    .collect(),
                ..answered(None)
            },
        };
        Some(SavedValueARetypeCarries {
            the_comp,
            level: level.to_vec(),
            node: node.to_owned(),
            held_under: retype.held_under,
            answered,
        })
    }
}
