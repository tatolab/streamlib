// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::live_application_and_reversal::{
    close_the_graph_edits_of_each_comp, take_back_the_graph_edits_of_each_comp,
};
use super::placements_reconciled_in_the_batch::PlacementsReconciledInTheirBatches;
use super::*;
use streamlib::sdk::graph::graph_fragment_flattening::{
    GRAPH_FRAGMENT_NODE_PATH_SEPARATOR, RunningNodeOfAComp,
};
use streamlib::sdk::graph::input_values::InputValueToSetLive;

/// The requests of one transaction, each with the project id it names, and what becomes of each
/// saved value they retype, worked out before the transaction took any lock.
pub(super) struct TheRequestsOfATransaction<'worked_out> {
    pub(super) requests_and_the_project_id_each_names: Vec<(CompGraphAction, String)>,
    /// The comp of an open project each request names by its asset, in the same order.
    pub(super) comp_each_request_names: &'worked_out [Option<CompAnOperationNames>],
    pub(super) saved_value_retypes_worked_out_before_the_edit:
        &'worked_out SavedValueRetypesWorkedOutBeforeTheEdit,
}

impl CompGraphTransactionExecutor<'_> {
    /// Apply each request, to the loaded project it names, as one transaction by `author`, to the
    /// project `project_repository_held` holds when the transaction is committed.
    pub(super) fn apply_the_requests(
        &self,
        requests: TheRequestsOfATransaction<'_>,
        mode: GraphEditMode,
        author: &ProjectTransactionAuthor,
        idempotency_key: Option<&ProjectActionIdempotencyKey>,
        project_locations: &HashMap<String, ProjectLocation>,
        project_repository_held: Option<&mut ProjectRepository>,
    ) -> Result<GraphTransactionToolResult, GraphTransactionRefusal> {
        let TheRequestsOfATransaction {
            requests_and_the_project_id_each_names,
            comp_each_request_names,
            saved_value_retypes_worked_out_before_the_edit,
        } = requests;
        // An edit naming a comp of an open project is named back, to its caller, by the comp's
        // asset and the level inside the comp.
        let the_comp_and_its_level = |request_index: usize, request: &CompGraphAction| {
            comp_each_request_names
                .get(request_index)
                .copied()
                .flatten()
                .map(|named| {
                    (
                        named.comp,
                        request.level()[named.levels_reaching_it.min(request.level().len())..]
                            .to_vec(),
                    )
                })
        };
        // An edit inside a comp of an open project is kept as its caller sent it: to the comp's
        // asset, at the level inside the comp.
        let actions_as_sent: Vec<ProjectAction> = requests_and_the_project_id_each_names
            .iter()
            .enumerate()
            .map(|(request_index, (request, _))| {
                let as_sent = match the_comp_and_its_level(request_index, request) {
                    Some((comp, level_inside_the_comp)) => {
                        let levels_reaching_it =
                            request.level().len() - level_inside_the_comp.len();
                        (0..levels_reaching_it)
                            .try_fold(request.clone(), |request, _| {
                                request
                                    .inside_its_outermost_placement()
                                    .map(|(_, inside)| inside)
                            })
                            .map_or_else(|| request.clone(), |inside| inside.map_comp(|_| comp))
                    }
                    None => request.clone(),
                };
                ProjectAction::CompGraph(as_sent)
            })
            .collect();
        let mut project_ids_in_order: Vec<String> = Vec::new();
        for (_, project_id) in &requests_and_the_project_id_each_names {
            if !project_ids_in_order.contains(project_id) {
                project_ids_in_order.push(project_id.clone());
            }
        }

        let projects_to_edit = match project_repository_held {
            Some(_) => Some(
                self.operations_on_the_loaded_projects
                    .the_projects_to_read_or_edit(&project_ids_in_order)
                    .map_err(GraphTransactionRefusal::of_the_whole_transaction)?,
            ),
            None => None,
        };
        let mut loaded_projects: BTreeMap<String, ProjectATransactionEdits> = BTreeMap::new();
        let mut former_port_names_moved: Vec<ProjectOperation> = Vec::new();
        // A committed transaction also holds a batch open on each loaded project an edit of the
        // project's comps reaches through a placement, so each is brought to what it places
        // within the transaction, and refuses it whole.
        let mut placements_not_named: BTreeMap<String, LoadedCompHoldingACompFragment> =
            match &project_repository_held {
                Some(project_repository) => self
                    .the_placements_an_edit_can_reach(
                        self.the_loaded_comps_holding_a_comp_fragment_an_edit_reaches(
                            project_repository.project_directory(),
                        ),
                        &project_ids_in_order,
                        project_ids_in_order
                            .iter()
                            .filter_map(|project_id| project_locations.get(project_id))
                            .filter(|project_location| {
                                project_location.project
                                    == project_repository.project_file().project
                            })
                            .map(|project_location| project_location.comp_asset),
                        project_repository,
                    )
                    .into_iter()
                    .map(|placement| (placement.project_id.clone(), placement))
                    .collect(),
                None => BTreeMap::new(),
            };
        let mut placements: BTreeMap<String, ProjectATransactionEdits> = BTreeMap::new();
        // Every batch opens before any edit is applied, in the order of the project ids, so two
        // transactions editing the same projects never each wait on a batch the other holds.
        let mut project_ids_a_batch_opens_on = project_ids_in_order.clone();
        project_ids_a_batch_opens_on.extend(placements_not_named.keys().cloned());
        project_ids_a_batch_opens_on.sort();
        for project_id in &project_ids_a_batch_opens_on {
            if let Some(placement) = placements_not_named.remove(project_id) {
                placements.insert(
                    project_id.clone(),
                    self.a_placement_with_its_batch_open(
                        placement,
                        project_repository_held.as_deref(),
                    )?,
                );
                continue;
            }
            let project_runtime_operations = match &projects_to_edit {
                Some(projects_to_edit) => projects_to_edit.runtime_operations_of(project_id),
                None => self
                    .operations_on_the_loaded_projects
                    .runtime_operations_of_the_project_a_call_names(project_id),
            }
            .map_err(GraphTransactionRefusal::of_the_whole_transaction)?;
            let project_location = project_locations.get(project_id).cloned().ok_or_else(|| {
                GraphTransactionRefusal::of_the_whole_transaction(format!(
                    "project `{project_id}` is not loaded"
                ))
            })?;
            let staged_graph = match &project_repository_held {
                Some(project_repository) => {
                    if project_location.project != project_repository.project_file().project {
                        return Err(GraphTransactionRefusal::of_the_whole_transaction(format!(
                            "a transaction edits the projects of one project, and `{project_id}` \
                             is of the project {}, not {}",
                            project_location.project,
                            project_repository.project_file().project
                        )));
                    }
                    let mut staged_graph = self.the_comp_graph_document_as_it_stands(
                        Some(&**project_repository),
                        project_location.comp_asset,
                        project_runtime_operations.as_ref(),
                    )?;
                    move_each_former_port_name(
                        project_location.comp_asset,
                        &mut staged_graph,
                        project_runtime_operations.as_ref(),
                        &mut former_port_names_moved,
                    )?;
                    staged_graph
                }
                None => self.the_comp_graph_document_as_it_stands(
                    None,
                    project_location.comp_asset,
                    project_runtime_operations.as_ref(),
                )?,
            };
            loaded_projects.insert(
                project_id.clone(),
                ProjectATransactionEdits::new(
                    project_runtime_operations,
                    project_location,
                    staged_graph,
                )
                .map_err(GraphTransactionRefusal::of_the_whole_transaction)?,
            );
        }

        let staged_graph_of_each_comp_not_running = match project_repository_held.as_deref() {
            Some(project_repository) => the_placed_comps_with_each_former_port_name_moved(
                &loaded_projects,
                project_repository,
                &mut former_port_names_moved,
            )?,
            None => BTreeMap::new(),
        };
        // Joined once the named comps' placed comps are staged, so a placement of a comp
        // no comp the transaction names places is never staged as one a request reaches.
        loaded_projects.extend(placements);

        let mut staged = WhatTheTransactionHasStaged {
            projects: loaded_projects,
            staged_graph_of_each_comp_not_running,
            comps_taking_their_edits_through_their_staged_graph: BTreeSet::new(),
            comps_taking_their_edits_through_their_staged_document: BTreeSet::new(),
            comps_the_running_project_holds_as_staged: BTreeMap::new(),
            project_repository: project_repository_held.as_deref(),
            node_by_label: HashMap::new(),
            what_the_answer_names_of_each_added_node: HashMap::new(),
            saved_value_retypes_worked_out_before_the_edit,
        };
        self.refuse_a_value_an_input_does_not_take_before_any_is_applied(
            &requests_and_the_project_id_each_names,
            &staged,
        )?;

        let mut overridden_by_links: Vec<GraphTransactionInputOverriddenByALink> = Vec::new();
        let mut saved_values_retyped: Vec<GraphTransactionSavedValueRetyped> = Vec::new();
        let mut applied_live: Vec<(String, OneOperationAppliedLive)> = Vec::new();
        let mut operations_answered: Vec<(String, CompGraphOperation)> = Vec::new();
        let mut why_each_link_was_made_unjudged = BTreeMap::new();
        let mut links_made_unjudged_as_kept = Vec::new();
        let mut project_operations: Vec<ProjectOperation> = Vec::new();
        let request_count = requests_and_the_project_id_each_names.len();
        let mut the_one_request_and_its_comp = None;
        for (request_index, (request, project_id)) in requests_and_the_project_id_each_names
            .into_iter()
            .enumerate()
        {
            // An edit inside a comp of the open project running it is named, to its caller, by
            // the comp's asset and the level inside the comp.
            let runs_an_open_project = staged.projects.get(&project_id).is_some_and(|held| {
                held.project_location.comp_asset == held.project_location.project
            });
            let (comp_as_named, level_as_named) = match (
                the_comp_and_its_level(request_index, &request),
                request.level().split_first(),
            ) {
                (Some((comp, level_inside_the_comp)), _) => {
                    (comp.to_string(), level_inside_the_comp)
                }
                (None, Some((comp, level_inside_the_comp))) if runs_an_open_project => {
                    (comp.to_string(), level_inside_the_comp.to_vec())
                }
                _ => (project_id.clone(), request.level().to_vec()),
            };
            let what_the_request_names =
                what_a_graph_action_names(&request).made_in(WhereAnOperationEdits {
                    project_id: &comp_as_named,
                    level: &level_as_named,
                    level_holds_both_link_ends: self
                        .the_level_holds_both_ends_of_the_link_the_request_names(
                            &request,
                            &project_id,
                            &staged,
                        ),
                });
            let name_of_the_comp_the_request_edits = request
                .level()
                .first()
                .filter(|_| runs_an_open_project)
                .and_then(|comp| {
                    let root = &staged.projects.get(&project_id)?.staged_graph;
                    Some(root.node(*comp).ok()?.name)
                });
            if request_count == 1 {
                the_one_request_and_its_comp = Some((
                    request_index,
                    what_the_request_names.clone(),
                    name_of_the_comp_the_request_edits.clone(),
                ));
            }
            let applied = match self.apply_one_action(request, &project_id, &mut staged) {
                Ok(applied) => applied,
                Err(refusal) => {
                    let refusal = match &name_of_the_comp_the_request_edits {
                        Some(comp_name) => {
                            refusal.naming_each_node_of_the_comp_by_its_own_name(comp_name)
                        }
                        None => refusal,
                    };
                    take_back_the_graph_edits_of_each_comp(&mut staged.projects);
                    self.put_back_what_the_refused_transaction_ran(
                        &staged.projects,
                        applied_live,
                        PlacementsReconciledInTheirBatches::default(),
                    );
                    return Err(GraphTransactionRefusal::of_the_operation(
                        request_index,
                        what_the_request_names,
                        refusal,
                    ));
                }
            };
            for applied in applied {
                why_each_link_was_made_unjudged.extend(
                    applied
                        .links_made_unjudged
                        .into_iter()
                        .map(|(link, why)| ((comp_as_named.clone(), link), why)),
                );
                links_made_unjudged_as_kept.extend(applied.links_made_unjudged_as_kept);
                operations_answered.push((comp_as_named.clone(), applied.operation_answered));
                project_operations.extend(applied.project_operations);
                overridden_by_links.extend(applied.overridden_by_a_link);
                saved_values_retyped.extend(applied.saved_value_retyped);
                if let Some(applied_live_now) = applied.applied_live {
                    applied_live.push((project_id.clone(), applied_live_now));
                }
            }
        }

        let mut placements_reconciled = PlacementsReconciledInTheirBatches::default();
        if let Some(project_repository) = staged.project_repository
            && let Err(refusal) = self.reconcile_each_placement_in_its_batch(
                &staged.projects,
                &project_ids_in_order,
                &staged.comps_taking_their_edits_through_their_staged_graph,
                staged.the_graphs_a_placement_reads(),
                project_repository,
                &mut placements_reconciled,
            )
        {
            take_back_the_graph_edits_of_each_comp(&mut staged.projects);
            self.put_back_what_the_refused_transaction_ran(
                &staged.projects,
                applied_live,
                placements_reconciled,
            );
            // A comp's edit reaches the open project as its placement is reconciled, so a
            // refusal there of a transaction's one operation is that operation's.
            return Err(match the_one_request_and_its_comp {
                Some((request_index, what_the_request_names, comp_name)) => refusal
                    .the_refusal_of_its_one_operation(
                        request_index,
                        what_the_request_names,
                        comp_name.as_deref(),
                    ),
                None => refusal,
            });
        }
        if let Err(refusal) = close_the_graph_edits_of_each_comp(&mut staged.projects) {
            self.put_back_what_the_refused_transaction_ran(
                &staged.projects,
                applied_live,
                placements_reconciled,
            );
            return Err(GraphTransactionRefusal::of_the_whole_transaction(refusal));
        }
        let WhatTheTransactionHasStaged {
            projects: loaded_projects,
            what_the_answer_names_of_each_added_node,
            ..
        } = staged;
        if !project_operations.is_empty() {
            project_operations.splice(0..0, former_port_names_moved);
        }
        let (transaction, commit) = match project_repository_held {
            None => (None, None),
            Some(_) if project_operations.is_empty() => (None, None),
            Some(project_repository) => {
                match project_repository.apply_project_operations_answered(
                    author,
                    idempotency_key,
                    ProjectTransactionAsSentAndAnswered {
                        actions_as_sent,
                        inputs_overridden_by_links: overridden_by_links.clone(),
                        nodes_inserted_on_links: the_nodes_inserted_on_links(
                            &what_the_answer_names_of_each_added_node,
                        ),
                        links_made_unjudged: links_made_unjudged_as_kept,
                    },
                    project_operations,
                    ProjectTransactionLineage::NewEdit,
                ) {
                    Ok(outcome) => {
                        self.project_repositories
                            .announce_the_transaction_if_applied_now(project_repository, &outcome);
                        let applied = outcome.into_applied_transaction();
                        (
                            Some(applied.transaction.transaction.to_string()),
                            Some(applied.commit),
                        )
                    }
                    Err(refusal) => {
                        self.put_back_what_the_refused_transaction_ran(
                            &loaded_projects,
                            applied_live,
                            placements_reconciled,
                        );
                        return Err(refusal.into());
                    }
                }
            }
        };

        Ok(self.the_answer_of_a_graph_transaction(
            mode,
            transaction,
            commit,
            &|project_id| {
                loaded_projects
                    .get(project_id)
                    .map(|loaded_project| Arc::clone(&loaded_project.project_runtime_operations))
                    .or_else(|| self.the_operations_running(project_id))
            },
            operations_answered,
            WhatAnAnswerNamesBesideItsOperations {
                what_the_answer_names_of_each_added_node: &what_the_answer_names_of_each_added_node,
                overridden_by_links,
                why_each_link_was_made_unjudged,
                saved_values_retyped,
            },
        ))
    }

    /// Apply `request`, an action on the loaded project `project_id`: an edit of its own level
    /// made on its running comp and staged on its document, and one that reaches a running
    /// comp only through the documents — inside a placed comp, or placing one — staged on
    /// the documents it changes, each loaded comp it changes brought to them in its batch
    /// before the transaction commits. A project of
    /// `comps_taking_their_edits_through_their_staged_graph` takes each later edit that way
    /// too, so its running project takes the transaction's edits in order.
    pub(super) fn apply_one_request(
        &self,
        request: CompGraphAction,
        project_id: &str,
        staged: &mut WhatTheTransactionHasStaged<'_>,
    ) -> Result<OneGraphRequestApplied, GraphRequestRefusal> {
        let WhatTheTransactionHasStaged {
            projects: loaded_projects,
            staged_graph_of_each_comp_not_running,
            comps_taking_their_edits_through_their_staged_graph,
            comps_taking_their_edits_through_their_staged_document,
            comps_the_running_project_holds_as_staged,
            project_repository,
            node_by_label,
            what_the_answer_names_of_each_added_node,
            ..
        } = staged;
        let project_repository = *project_repository;
        let label = match &request {
            CompGraphAction::AddNode { label, .. }
            | CompGraphAction::ImportGraphGenerator { label, .. }
            | CompGraphAction::UseDependencyComp { label, .. }
            | CompGraphAction::CollapseSelectionIntoSubgraph { label, .. } => label.clone(),
            _ => None,
        };
        let level = request.level().to_vec();
        let loaded_project = loaded_projects
            .get(project_id)
            .ok_or_else(|| format!("project `{project_id}` is not loaded"))?;
        let project_runtime_operations = Arc::clone(&loaded_project.project_runtime_operations);
        let reached = self.the_level_a_request_reaches(
            project_id,
            &level,
            loaded_projects,
            staged_graph_of_each_comp_not_running,
            project_repository,
        )?;
        let level_as_drawn = reached.the_document_as_drawn()?;
        // A comp's own level, placed by the open project's root, runs in the project's live
        // graph, each of its nodes named there under the comp's placement.
        let name_of_the_comp_running_the_level =
            if reached.runs_as_a_top_level() && !reached.is_the_projects_own_level() {
                let placement = *level
                    .first()
                    .ok_or("a comp's own level is reached through its placement")?;
                Some(loaded_project.staged_graph.node(placement)?.name)
            } else {
                None
            };
        let request = the_request_under_the_current_port_names(
            request,
            &level_as_drawn,
            node_by_label,
            project_runtime_operations.as_ref(),
        );

        let run_the_graph_generator =
            |generator: &str,
             fragment_name: Option<&str>,
             promoted_settings: &Map<String, Value>| {
                self.operations_on_the_loaded_projects
                    .run_a_graph_generator_in_the_interpreter_of_the_comp_a_call_names(
                        project_id,
                        generator,
                        fragment_name,
                        promoted_settings,
                    )
                    .map_err(GraphRequestRefusal::from)
            };
        let place_the_imported_project = |fragment_node: Uuid, held_comp: &Value| {
            let project_repository = project_repository.ok_or_else(|| {
                "an imported comp is placed from the project's `imports/` folder; place it \
                 with `mode` `commit`"
                    .to_owned()
            })?;
            the_fragment_an_imported_comp_places(
                project_repository.project_directory(),
                fragment_node,
                held_comp,
            )
        };
        let document_of_a_placed_comp = |held_comp: &Value| {
            let project_repository = project_repository.ok_or_else(|| {
                format!(
                    "a placed comp is unlocked from its document: {}",
                    DOCUMENTS_FIRST
                )
            })?;
            the_document_a_placed_comp_holds(
                held_comp,
                loaded_projects,
                staged_graph_of_each_comp_not_running,
                project_repository,
            )
        };
        let pin_type_of_an_output_port = |end: &CompGraphDocumentLinkEnd| {
            let rendered_graph = self
                .async_runtime
                .block_on(project_runtime_operations.to_json_async())?;
            Ok(the_pin_type_of_an_output_port_in(
                &rendered_graph,
                end,
                &|node_type| project_runtime_operations.the_ports_a_node_type_declares(node_type),
            )?)
        };
        let function_nodes_of_the_running_project = || {
            let rendered_graph = self
                .async_runtime
                .block_on(project_runtime_operations.to_json_async())?;
            Ok(the_function_nodes_of_the_render(&rendered_graph))
        };
        let the_comp_takes_its_edits_through_its_staged_graph =
            comps_taking_their_edits_through_their_staged_graph.contains(project_id)
                || (name_of_the_comp_running_the_level.is_some()
                    && comps_taking_their_edits_through_their_staged_document
                        .contains(&reached.comp));
        // A comp's own level runs as a top level does, so a link there is judged, and bridged
        // by a convert node, as one on a project's own level is.
        let judged_by_node_types_before_commit = if !reached.runs_as_a_top_level() {
            Some(WhyConnectPlacesNoConvertNode::TheLinkIsAtAPlacedLevel)
        } else if the_comp_takes_its_edits_through_its_staged_graph {
            Some(WhyConnectPlacesNoConvertNode::TheCompTakesItsEditsThroughItsStagedGraph)
        } else {
            None
        };
        let refuse_a_link_judged_before_commit = |link: &CompGraphDocumentLink| {
            judged_by_node_types_before_commit.map_or(Ok(()), |because| {
                refuse_a_link_judged_by_the_node_types_of_its_level(
                    project_runtime_operations.as_ref(),
                    &level_as_drawn,
                    link,
                    because,
                )
            })
        };
        let convert_node_a_link_needs = |link: &CompGraphDocumentLink| {
            if !reached.runs_as_a_top_level() {
                // Judged once the edit is made on the level's document, which refuses a link
                // only a convert node bridges there.
                return Ok(None);
            }
            if judged_by_node_types_before_commit.is_some() {
                refuse_a_link_judged_before_commit(link)?;
                return Ok(None);
            }
            the_convert_node_a_live_connect_places(project_runtime_operations.as_ref(), link)
        };
        let mut placed_comp_a_collapse_saves = None;
        let mut node_inserted_because = None;
        let mut edit_as_drawn = graph_operation_for_the_request(
            request,
            &level_as_drawn,
            node_by_label,
            &WhatAGraphRequestReadsOfItsCompAndProject {
                run_the_graph_generator: &run_the_graph_generator,
                place_the_imported_project: &place_the_imported_project,
                document_of_a_placed_comp: &document_of_a_placed_comp,
                pin_type_of_an_output_port: &pin_type_of_an_output_port,
                function_nodes_of_the_running_project: &function_nodes_of_the_running_project,
                convert_node_a_link_needs: &convert_node_a_link_needs,
                refuse_a_link_judged_before_commit: &refuse_a_link_judged_before_commit,
            },
            &mut placed_comp_a_collapse_saves,
            &mut node_inserted_because,
        )?;
        if let CompGraphOperation::Connect { link } = &edit_as_drawn {
            refuse_a_link_the_graph_already_holds(&level_as_drawn, link)?;
        }
        let overridden_by_a_link = match &edit_as_drawn {
            CompGraphOperation::SetNodeInputValue {
                node,
                input,
                member,
                to,
                ..
            } => {
                let set_on = level_as_drawn.node(*node)?;
                if its_input_values_are_checked(&set_on) {
                    refuse_a_value_the_input_does_not_take(
                        project_runtime_operations.as_ref(),
                        &set_on,
                        &input_values_after_the_set(
                            &set_on.input_values,
                            input,
                            member.as_deref(),
                            to.as_ref(),
                        ),
                        input,
                        member.as_deref(),
                        to.as_ref(),
                        Some("/value"),
                    )?;
                }
                to.as_ref().and_then(|_| {
                    the_link_overriding_the_input(&level_as_drawn, project_id, *node, input)
                })
            }
            _ => None,
        };
        // A comp's `GraphInput`, `GraphOutput` and variables are drawn, as a comp's own are,
        // so an edit of one is made on the comp's document.
        let of_a_node_type_of_the_graph_itself = |node: Uuid| {
            level_as_drawn
                .node(node)
                .is_ok_and(|held| is_a_node_type_of_the_graph_itself(&held.node_type))
        };
        let edits_a_node_of_the_graph_itself = match &edit_as_drawn {
            CompGraphOperation::AddNode { node, .. }
            | CompGraphOperation::RemoveNode { node, .. } => {
                is_a_node_type_of_the_graph_itself(&node.node_type)
            }
            CompGraphOperation::Connect { link } | CompGraphOperation::Disconnect { link } => {
                of_a_node_type_of_the_graph_itself(link.source.node)
                    || of_a_node_type_of_the_graph_itself(link.target.node)
            }
            other => other.node().is_some_and(of_a_node_type_of_the_graph_itself),
        };
        let made_on_the_running_project_now = (reached.is_the_projects_own_level()
            || (name_of_the_comp_running_the_level.is_some()
                && !edits_a_node_of_the_graph_itself
                && !project_runtime_operations
                    .the_live_graph_takes_the_operation_only_as_drawn(&edit_as_drawn)))
            && !edit_as_drawn.reaches_a_running_project_only_through_its_staged_graph()
            && !the_comp_takes_its_edits_through_its_staged_graph;
        if let CompGraphOperation::AddNode { node, .. } = &mut edit_as_drawn
            && node.name.is_empty()
            && !(made_on_the_running_project_now && reached.is_the_projects_own_level())
        {
            let names_at_the_level: std::collections::HashSet<String> = level_as_drawn
                .nodes()
                .into_iter()
                .map(|held| held.name)
                .collect();
            node.name = project_runtime_operations
                .the_name_a_node_added_with_none_takes(&node.node_type, &names_at_the_level)?;
        }

        let mut project_operations = Vec::new();
        if let Some(collapsed) = placed_comp_a_collapse_saves {
            project_operations.push(collapsed.creation);
            staged_graph_of_each_comp_not_running.insert(collapsed.placed_comp, collapsed.document);
        }
        if made_on_the_running_project_now {
            let value_the_running_input_held = match &edit_as_drawn {
                CompGraphOperation::SetNodeInputValue { node, input, .. } => {
                    Some(the_value_a_running_node_holds_on_the_input(
                        &self
                            .async_runtime
                            .block_on(project_runtime_operations.to_json_async())?,
                        *node,
                        input,
                    ))
                }
                _ => None,
            };
            let path_of_the_comp = name_of_the_comp_running_the_level
                .as_deref()
                .map(|comp| format!("{comp}{GRAPH_FRAGMENT_NODE_PATH_SEPARATOR}"));
            let edit_as_run = match &path_of_the_comp {
                Some(path) => edit_as_drawn.with_each_node_name_as(|name| format!("{path}{name}")),
                None => edit_as_drawn,
            };
            let graph_edit_batch = the_open_batch_of(loaded_projects, project_id)?;
            let applied = self
                .async_runtime
                .block_on(graph_edit_batch.apply_a_comp_graph_operation_live(edit_as_run))?;
            let applied_on_the_running_project = match (&applied, value_the_running_input_held) {
                (
                    CompGraphOperation::SetNodeInputValue {
                        node,
                        input,
                        member,
                        to,
                        ..
                    },
                    Some(held),
                ) => OneOperationAppliedLive {
                    operation: CompGraphOperation::SetNodeInputValue {
                        node: *node,
                        input: input.clone(),
                        member: member.clone(),
                        from: the_value_held_on_the_input_or_its_member(
                            held.saved.as_ref(),
                            member.as_deref(),
                        )
                        .cloned(),
                        to: to.clone(),
                    },
                    live_value_it_replaced: held.live.map(|value| InputValueToSetLive {
                        node: *node,
                        input: input.clone(),
                        member: None,
                        value: Some(value),
                    }),
                },
                _ => OneOperationAppliedLive::replacing_no_live_value(applied.clone()),
            };
            // The engine answers a node's name as it was given, or cast as it runs.
            let applied = match (
                &path_of_the_comp,
                name_of_the_comp_running_the_level.as_deref(),
            ) {
                (Some(path), Some(comp)) => applied.with_each_node_name_as(|name| {
                    name.strip_prefix(path.as_str())
                        .map(str::to_owned)
                        .or_else(|| {
                            RunningNodeOfAComp::of_the_running_name_cast(
                                name,
                                &std::collections::HashSet::from([comp]),
                            )
                            .map(|running| running.own_name)
                        })
                        .unwrap_or_else(|| name.to_owned())
                }),
                _ => applied,
            };
            let staged = if reached.is_the_projects_own_level() {
                loaded_projects
                    .get_mut(project_id)
                    .ok_or_else(|| format!("project `{project_id}` is not loaded"))?
                    .staged_graph
                    .apply(&applied)
            } else {
                let mut comp_document = reached.document.clone();
                comp_document.apply(&applied).map(|()| {
                    // The running project holds the comp as staged while each of its edits so
                    // far was made on the running project, starting from its document on disk.
                    let held_as_staged_before = match comps_the_running_project_holds_as_staged
                        .get(&reached.comp)
                    {
                        Some(held_as_staged) => held_as_staged.as_ref() == Some(&reached.document),
                        None => project_repository
                            .and_then(|repository| {
                                repository.comp_graph_document(reached.comp).ok()
                            })
                            .is_some_and(|on_disk| on_disk == reached.document),
                    };
                    comps_the_running_project_holds_as_staged.insert(
                        reached.comp,
                        held_as_staged_before.then(|| comp_document.clone()),
                    );
                    staged_graph_of_each_comp_not_running.insert(reached.comp, comp_document);
                })
            };
            if let Err(why) = staged {
                self.reverse_one_operation_applied_live(
                    project_id,
                    project_runtime_operations.as_ref(),
                    the_open_batch_of(loaded_projects, project_id).ok(),
                    &applied_on_the_running_project,
                );
                return Err(format!(
                    "project `{project_id}`'s graph document does not hold what its running graph \
                     does: {why}"
                )
                .into());
            }
            record_what_the_answer_names_of_the_node_the_operation_adds(
                label,
                node_inserted_because,
                &applied,
                &|own| own,
                what_the_answer_names_of_each_added_node,
            );
            project_operations.push(ProjectOperation::CompGraph(GraphOperationOnAComp {
                comp: reached.comp,
                graph_operation: applied.clone(),
            }));
            return Ok(OneGraphRequestApplied {
                operation_answered: applied,
                applied_live: Some(applied_on_the_running_project),
                project_operations,
                overridden_by_a_link,
                links_made_unjudged: Vec::new(),
                links_made_unjudged_as_kept: Vec::new(),
                saved_value_retyped: None,
            });
        }

        if project_repository.is_none() {
            return Err(format!(
                "the edit places a comp, or is made inside one, and is refused live: {}",
                DOCUMENTS_FIRST
            )
            .into());
        }
        let edit = reached.the_operation_on_the_document(edit_as_drawn)?;
        if let Some((node_type, node_name, input_values)) =
            the_graph_node_an_edit_adds_or_configures(&edit, &reached.document)
        {
            self.async_runtime.block_on(
                project_runtime_operations.refuse_a_node_a_live_add_would_refuse(
                    &node_type,
                    &node_name,
                    &input_values,
                ),
            )?;
        }
        let mut placed_document_after_the_edit = reached.document.clone();
        placed_document_after_the_edit.apply(&edit)?;
        // A link made on a comp's own level through its document is judged by the node types at
        // each end, as a comp's own level judges one it draws first, its interface and
        // variables among them.
        if name_of_the_comp_running_the_level.is_some() {
            for link in the_links_an_operation_makes(&edit) {
                refuse_a_link_judged_by_the_node_types_of_its_level(
                    project_runtime_operations.as_ref(),
                    &placed_document_after_the_edit,
                    link,
                    WhyConnectPlacesNoConvertNode::TheCompTakesItsEditsThroughItsStagedGraph,
                )?;
            }
        }
        let why_each_link_goes_unjudged = if reached.is_the_projects_own_level() {
            Vec::new()
        } else {
            why_each_link_an_edit_makes_at_a_placed_level_goes_unjudged(
                project_runtime_operations.as_ref(),
                &reached.document,
                &edit,
            )?
        };
        let operation_answered =
            reached.the_operation_as_drawn(&edit, &placed_document_after_the_edit)?;
        let mut links_made_unjudged = Vec::new();
        let mut links_made_unjudged_as_kept = Vec::new();
        for ((drawn, kept), why) in the_links_an_operation_makes(&operation_answered)
            .iter()
            .zip(the_links_an_operation_makes(&edit))
            .zip(why_each_link_goes_unjudged)
        {
            let Some(why) = why else { continue };
            links_made_unjudged.push((drawn.clone(), why.clone()));
            links_made_unjudged_as_kept.push(ProjectTransactionLinkMadeUnjudged {
                comp: reached.comp,
                link: kept.clone(),
                why,
            });
        }
        record_what_the_answer_names_of_the_node_the_operation_adds(
            label,
            node_inserted_because,
            &edit,
            &|own| reached.the_drawn_uuid_of(own),
            what_the_answer_names_of_each_added_node,
        );
        for labeled in node_by_label.values_mut() {
            if edit.node() == Some(*labeled) && !reached.is_the_projects_own_level() {
                *labeled = reached.the_drawn_uuid_of(*labeled);
            }
        }
        if reached.is_the_projects_own_level() {
            comps_taking_their_edits_through_their_staged_graph.insert(project_id.to_owned());
        } else if name_of_the_comp_running_the_level.is_some() {
            comps_taking_their_edits_through_their_staged_document.insert(reached.comp);
        }
        project_operations.push(ProjectOperation::CompGraph(GraphOperationOnAComp {
            comp: reached.comp,
            graph_operation: edit,
        }));
        if let Some(project_repository) = project_repository {
            for (placing_project, carry) in self.the_links_carried_in_every_project_placing(
                &reached,
                &placed_document_after_the_edit,
                loaded_projects,
                staged_graph_of_each_comp_not_running,
                project_repository,
            )? {
                if let Some((placing_project_id, _)) = loaded_projects
                    .iter()
                    .find(|(_, held)| held.project_location.comp_asset == placing_project)
                {
                    comps_taking_their_edits_through_their_staged_graph
                        .insert(placing_project_id.clone());
                }
                project_operations.push(ProjectOperation::CompGraph(GraphOperationOnAComp {
                    comp: placing_project,
                    graph_operation: carry,
                }));
            }
        }
        match loaded_projects
            .values_mut()
            .find(|held| held.project_location.comp_asset == reached.comp)
        {
            Some(held) => held.staged_graph = placed_document_after_the_edit,
            None => {
                staged_graph_of_each_comp_not_running
                    .insert(reached.comp, placed_document_after_the_edit);
            }
        }
        Ok(OneGraphRequestApplied {
            operation_answered,
            applied_live: None,
            project_operations,
            overridden_by_a_link,
            links_made_unjudged,
            links_made_unjudged_as_kept,
            saved_value_retyped: None,
        })
    }

    /// Each comp of the project placing the comp `reached` is the level of, by its comp
    /// asset, with the operation carrying its links onto that comp's ports across the edit that
    /// leaves its document as `placed_document_after_the_edit`, each staged on the placing
    /// comp's document; a comp the transaction saves is among them.
    fn the_links_carried_in_every_project_placing(
        &self,
        reached: &CompGraphLevelOfAPlacedComp,
        placed_document_after_the_edit: &CompGraphDocument,
        loaded_projects: &mut BTreeMap<String, ProjectATransactionEdits>,
        staged_graph_of_each_comp_not_running: &mut BTreeMap<Uuid, CompGraphDocument>,
        project_repository: &ProjectRepository,
    ) -> Result<Vec<(Uuid, CompGraphOperation)>, GraphRequestRefusal> {
        if reached.is_the_projects_own_level() {
            return Ok(Vec::new());
        }
        let mut comp_assets_of_the_project: BTreeSet<Uuid> = project_repository
            .assets()?
            .into_iter()
            .filter(|asset| asset.kind == ProjectAssetKind::Comp)
            .map(|asset| asset.asset)
            .collect();
        comp_assets_of_the_project.extend(staged_graph_of_each_comp_not_running.keys());
        let mut carried = Vec::new();
        for placing_project in comp_assets_of_the_project {
            if placing_project == reached.comp {
                continue;
            }
            let mut placing_document = the_staged_graph_of_the_comp(
                placing_project,
                loaded_projects,
                staged_graph_of_each_comp_not_running,
                project_repository,
            )?;
            let Some(carry) = placing_document.the_links_carried_onto_the_ports_of_a_placed_comp(
                reached.comp,
                &reached.document,
                placed_document_after_the_edit,
            )?
            else {
                continue;
            };
            placing_document.apply(&carry)?;
            match loaded_projects
                .values_mut()
                .find(|held| held.project_location.comp_asset == placing_project)
            {
                Some(held) => held.staged_graph = placing_document,
                None => {
                    staged_graph_of_each_comp_not_running.insert(placing_project, placing_document);
                }
            }
            carried.push((placing_project, carry));
        }
        Ok(carried)
    }
}
