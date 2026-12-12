// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The comp each operation of a transaction names, by its comp id or its comp asset's
//! UUID, read from one listing of the comps the runtime holds as the comp asset history
//! records and the project the operation applies to.

use streamlib::sdk::runtime::OpenProjectListing;

use super::*;

impl CompGraphTransactionExecutor<'_> {
    /// The comp asset each of `operations` names, in order, as the project's change feed
    /// keeps a refusal of them under: a comp's asset names the open project placing it, any
    /// other comp asset's UUID names itself, and a comp id the asset of the comp the
    /// runtime holds under it; a project id it holds no project under names none.
    pub(crate) fn the_comp_assets_the_operations_name(
        &self,
        operations: &[CompGraphAction<GraphEditComp>],
    ) -> Vec<Uuid> {
        let listings = self.operations_on_the_loaded_projects.list_open_projects();
        let the_comps = ProjectsTheRuntimeHolds::listed_in(&listings);
        operations
            .iter()
            .filter_map(|operation| match operation.comp() {
                GraphEditComp::CompAsset(comp_asset) => Some(
                    the_comps
                        .the_open_project_placing_the_comp(*comp_asset)
                        .map(|(project, _)| project)
                        .or_else(|| {
                            the_comps
                                .the_open_project_placing_the_comp_inside_another(*comp_asset)
                                .map(|(project, _, _)| project)
                        })
                        .unwrap_or(*comp_asset),
                ),
                GraphEditComp::ProjectId(project_id) => {
                    the_location_of_the_project_listed_as(&listings, project_id)
                        .map(|project_location| project_location.comp_asset)
                }
            })
            .collect()
    }
}

/// The location of the project `listings` lists under the project id `project_id`, when it lists
/// one with a location.
fn the_location_of_the_project_listed_as<'listed>(
    listings: &'listed [OpenProjectListing],
    project_id: &str,
) -> Option<&'listed ProjectLocation> {
    listings
        .iter()
        .find(|listing| listing.project_id == project_id)
        .and_then(|listing| listing.project_location.as_ref())
}

/// Where each operation of a transaction applies, at the operation's place: the id of the open
/// project it edits, and the comp it names inside that project when it names one.
pub(super) struct WhereEachOperationApplies {
    pub(super) project_id_of_each_request: Vec<String>,
    pub(super) comp_each_request_names: Vec<Option<CompAnOperationNames>>,
}

/// Each operation of `named`, as [`the_comp_each_operation_names`] answers them, apart from
/// where it applies.
pub(super) fn each_operation_apart_from_where_it_applies(
    named: Vec<(CompGraphAction, String, Option<CompAnOperationNames>)>,
) -> (Vec<CompGraphAction>, WhereEachOperationApplies) {
    let mut requests = Vec::with_capacity(named.len());
    let mut where_each_applies = WhereEachOperationApplies {
        project_id_of_each_request: Vec::with_capacity(named.len()),
        comp_each_request_names: Vec::with_capacity(named.len()),
    };
    for (request, project_id, comp) in named {
        requests.push(request);
        where_each_applies
            .project_id_of_each_request
            .push(project_id);
        where_each_applies.comp_each_request_names.push(comp);
    }
    (requests, where_each_applies)
}

/// Each of `operations` to the comp asset its `comp` names, with the project id of the
/// project it applies to, read from `listings`, one listing of the projects the runtime holds, as
/// [`ProjectsTheRuntimeHolds::the_comp_named`] reads it. A name that matches no project is
/// refused with `comp_not_found` at its operation, naming the projects the runtime holds.
pub(super) fn the_comp_each_operation_names(
    operations: Vec<CompGraphAction<GraphEditComp>>,
    listings: &[OpenProjectListing],
) -> Result<Vec<(CompGraphAction, String, Option<CompAnOperationNames>)>, GraphTransactionRefusal> {
    let the_comps = ProjectsTheRuntimeHolds::listed_in(listings);
    operations
        .into_iter()
        .enumerate()
        .map(|(operation_index, operation)| {
            let nested_comp = match operation.comp() {
                GraphEditComp::CompAsset(comp) => Some(*comp),
                GraphEditComp::ProjectId(_) => None,
            };
            match the_comps.the_comp_or_the_comp_named(operation.comp()) {
                Ok((comp_asset, project_id, None)) => {
                    Ok((operation.map_comp(|_| comp_asset), project_id, None))
                }
                Ok((project, project_id, Some(comp))) => Ok((
                    operation.map_comp(|_| project).under_the_placement(comp),
                    project_id,
                    Some(CompAnOperationNames {
                        comp,
                        levels_reaching_it: 1,
                    }),
                )),
                Err(runtime_words) => match nested_comp.and_then(|comp| {
                    the_comps
                        .the_open_project_placing_the_comp_inside_another(comp)
                        .map(|found| (comp, found))
                }) {
                    Some((comp, (project, project_id, placements))) => {
                        let levels_reaching_it = placements.len();
                        let operation = placements
                            .into_iter()
                            .rev()
                            .fold(operation.map_comp(|_| project), |operation, placing| {
                                operation.under_the_placement(placing)
                            });
                        Ok((
                            operation,
                            project_id,
                            Some(CompAnOperationNames {
                                comp,
                                levels_reaching_it,
                            }),
                        ))
                    }
                    None => Err(GraphTransactionRefusal::of_the_operation(
                        operation_index,
                        what_a_graph_action_names(&operation),
                        GraphRequestRefusal::coded(
                            RefusalCodeAndPlace::coded(ControlOperationRefusalCode::CompNotFound),
                            runtime_words,
                        ),
                    )),
                },
            }
        })
        .collect()
}

/// The comp of an open project an operation names by its asset, and how many entries of the
/// operation's level reach it from the project's root: one for a comp the root places, more
/// for one placed inside another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CompAnOperationNames {
    pub(super) comp: Uuid,
    pub(super) levels_reaching_it: usize,
}

/// The comps one listing of the runtime's comps holds, by comp id and by comp asset.
pub(crate) struct ProjectsTheRuntimeHolds<'listed> {
    listings: &'listed [OpenProjectListing],
    project_id_of_each_comp_asset: HashMap<Uuid, &'listed str>,
}

impl<'listed> ProjectsTheRuntimeHolds<'listed> {
    /// The comps `listings` lists; a comp asset two listings run is run by the loaded one
    /// over one only recorded.
    pub(crate) fn listed_in(listings: &'listed [OpenProjectListing]) -> Self {
        let mut listings_loaded_last: Vec<&OpenProjectListing> = listings.iter().collect();
        listings_loaded_last.sort_by_key(|listing| listing.node_count.is_some());
        let project_id_of_each_comp_asset = listings_loaded_last
            .into_iter()
            .filter_map(|listing| {
                Some((
                    listing.project_location.as_ref()?.comp_asset,
                    listing.project_id.as_str(),
                ))
            })
            .collect();
        Self {
            listings,
            project_id_of_each_comp_asset,
        }
    }

    /// The project whose graph places the comp `comp` at its top level, and the id it is held
    /// under, loaded or only recorded, when the runtime holds one that does.
    pub(crate) fn the_open_project_placing_the_comp(&self, comp: Uuid) -> Option<(Uuid, String)> {
        self.listings.iter().find_map(|listing| {
            let location = listing.project_location.as_ref()?;
            if location.comp_asset != location.project {
                return None;
            }
            streamlib_project_repository::the_top_level_comp_documents(
                &location.project_directory,
                location.project,
            )
            .ok()?
            .iter()
            .any(|comp_document| comp_document.comp_asset(location.project) == comp)
            .then(|| (location.project, listing.project_id.clone()))
        })
    }

    /// The open project placing the comp `comp` inside another of its comps, at any depth, the
    /// id it is held under, and the level its root reaches the comp through: the asset of the
    /// top-level comp, then each node placing the next comp, nearest first, under the UUID it is
    /// drawn under in that top-level comp.
    pub(crate) fn the_open_project_placing_the_comp_inside_another(
        &self,
        comp: Uuid,
    ) -> Option<(Uuid, String, Vec<Uuid>)> {
        self.listings.iter().find_map(|listing| {
            let location = listing.project_location.as_ref()?;
            if location.comp_asset != location.project {
                return None;
            }
            let document_of_each_comp: HashMap<Uuid, Value> =
                streamlib_project_repository::project_comp_documents(&location.project_directory)
                    .ok()?
                    .iter()
                    .filter_map(|document| {
                        let bytes = document.bytes.as_ref().ok()?;
                        Some((
                            document.comp_asset(location.project),
                            serde_json::from_slice(bytes).ok()?,
                        ))
                    })
                    .collect();
            // Each comp to look in, the level reaching it as drawn, and the own UUID of each
            // node placing a comp on the way, below the top-level comp.
            let mut to_visit: std::collections::VecDeque<(Uuid, Vec<Uuid>, Vec<Uuid>)> =
                streamlib_project_repository::the_top_level_comp_documents(
                    &location.project_directory,
                    location.project,
                )
                .ok()?
                .iter()
                .map(|top_level| {
                    let asset = top_level.comp_asset(location.project);
                    (asset, vec![asset], Vec::new())
                })
                .collect();
            let mut visited = HashSet::new();
            while let Some((placing_comp, placements, own_placing_nodes)) = to_visit.pop_front() {
                if !visited.insert(placing_comp) {
                    continue;
                }
                let Some(document) = document_of_each_comp.get(&placing_comp) else {
                    continue;
                };
                for node in document["nodes"].as_array().into_iter().flatten() {
                    let held = &node[NODE_INPUT_VALUES_KEY][COMP_NODE_HELD_COMP_CONFIG_KEY];
                    if node["type"] != COMP_NODE_TYPE || held.get("from").is_some() {
                        continue;
                    }
                    let (Some(placed), Some(placing_node)): (Option<Uuid>, Option<Uuid>) = (
                        held["asset"].as_str().and_then(|asset| asset.parse().ok()),
                        node["id"].as_str().and_then(|id| id.parse().ok()),
                    ) else {
                        continue;
                    };
                    let drawn = own_placing_nodes
                        .iter()
                        .rev()
                        .fold(placing_node, |own: Uuid, step| {
                            Uuid::new_v5(step, own.as_bytes())
                        });
                    let mut reaching_it = placements.clone();
                    reaching_it.push(drawn);
                    if placed == comp {
                        return Some((location.project, listing.project_id.clone(), reaching_it));
                    }
                    let mut own_placing_nodes = own_placing_nodes.clone();
                    own_placing_nodes.push(placing_node);
                    to_visit.push_back((placed, reaching_it, own_placing_nodes));
                }
            }
            None
        })
    }

    /// The project `project` names, as [`Self::the_comp_named`] finds it, with no comp; or else,
    /// for the asset of a comp an open project places at its top level, the project's asset and
    /// the id it runs under, with the comp.
    pub(crate) fn the_comp_or_the_comp_named(
        &self,
        the_comp: &GraphEditComp,
    ) -> Result<(Uuid, String, Option<Uuid>), String> {
        self.the_comp_named(the_comp)
            .map(|(comp_asset, project_id)| (comp_asset, project_id, None))
            .or_else(|runtime_words| match the_comp {
                GraphEditComp::CompAsset(comp) => self
                    .the_open_project_placing_the_comp(*comp)
                    .map(|(project, project_id)| (project, project_id, Some(*comp)))
                    .ok_or(runtime_words),
                GraphEditComp::ProjectId(_) => Err(runtime_words),
            })
    }

    /// Where the project listed under the project id `project_id` lives, when it is listed with a
    /// location.
    pub(crate) fn the_location_of(&self, project_id: &str) -> Option<&'listed ProjectLocation> {
        the_location_of_the_project_listed_as(self.listings, project_id)
    }

    /// The comp asset `the_comp` names and the project id of the project it applies to: a
    /// project id keeps the project it names, and a comp asset's UUID takes the project running it. The
    /// words of why, naming the projects the runtime holds, when it matches none.
    pub(crate) fn the_comp_named(
        &self,
        the_comp: &GraphEditComp,
    ) -> Result<(Uuid, String), String> {
        match the_comp {
            GraphEditComp::ProjectId(project_id) => {
                the_location_of_the_project_listed_as(self.listings, project_id)
                    .map(|project_location| (project_location.comp_asset, project_id.clone()))
                    .ok_or_else(|| {
                        the_words_of_a_project_id_no_comp_is_held_under(project_id, self.listings)
                    })
            }
            GraphEditComp::CompAsset(comp_asset) => self
                .project_id_of_each_comp_asset
                .get(comp_asset)
                .map(|project_id| (*comp_asset, (*project_id).to_owned()))
                .ok_or_else(|| {
                    the_words_of_a_comp_asset_no_comp_runs(
                        *comp_asset,
                        &self.project_id_of_each_comp_asset,
                    )
                }),
        }
    }
}

/// Why the project id `project_id` names no project, naming each project `listings` lists with a
/// location, the projects the runtime holds.
fn the_words_of_a_project_id_no_comp_is_held_under(
    project_id: &str,
    listings: &[OpenProjectListing],
) -> String {
    format!(
        "the runtime holds no project `{project_id}`; the comps it holds are: {}",
        sorted_and_joined_or_none(
            listings
                .iter()
                .filter(|listing| listing.project_location.is_some())
                .map(|listing| format!("`{}`", listing.project_id))
                .collect()
        )
    )
}

/// Why no comp runs the comp asset `comp_asset`, naming each comp asset of
/// `project_id_of_each_comp_asset` with the comp running it.
fn the_words_of_a_comp_asset_no_comp_runs(
    comp_asset: Uuid,
    project_id_of_each_comp_asset: &HashMap<Uuid, &str>,
) -> String {
    format!(
        "no comp the runtime holds runs the comp asset {comp_asset}; the comp assets it \
         holds are: {}",
        sorted_and_joined_or_none(
            project_id_of_each_comp_asset
                .iter()
                .map(|(comp_asset, project_id)| format!("{comp_asset} (project `{project_id}`)"))
                .collect()
        )
    )
}

/// `names`, sorted and joined by commas, or `none` when there are none.
fn sorted_and_joined_or_none(mut names: Vec<String>) -> String {
    if names.is_empty() {
        return "none".to_owned();
    }
    names.sort();
    names.join(", ")
}
