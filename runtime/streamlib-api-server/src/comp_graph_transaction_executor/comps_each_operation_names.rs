// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The comp each operation of a transaction names, by its comp id or its comp asset's
//! UUID, read from one listing of the comps the runtime holds as the comp asset history
//! records and the project the operation applies to.

use streamlib::sdk::runtime::OpenProjectListing;

use super::*;
use crate::control_operation_dispatcher::ControlOperationRefusal;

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
            .filter_map(|operation| {
                let named = operation.comp();
                match (the_comps.the_comp_or_project_named(named), named) {
                    (Ok(found), _) => Some(found.project),
                    (Err(_), GraphEditComp::CompAsset(comp_asset)) => Some(*comp_asset),
                    (Err(_), GraphEditComp::CompOfTheProject { project_id, .. }) => the_comps
                        .the_location_of(project_id)
                        .map(|project_location| project_location.comp_asset),
                    (Err(_), GraphEditComp::ProjectId(_)) => None,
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
/// [`ProjectsTheRuntimeHolds::the_comp_or_project_named`] reads it. A name that matches no
/// project, or two, is refused at its operation, naming the projects the runtime holds.
pub(super) fn the_comp_each_operation_names(
    operations: Vec<CompGraphAction<GraphEditComp>>,
    listings: &[OpenProjectListing],
) -> Result<Vec<(CompGraphAction, String, Option<CompAnOperationNames>)>, GraphTransactionRefusal> {
    let the_comps = ProjectsTheRuntimeHolds::listed_in(listings);
    operations
        .into_iter()
        .enumerate()
        .map(|(operation_index, operation)| {
            let found = the_comps
                .the_comp_or_project_named(operation.comp())
                .map_err(|refusal| {
                    GraphTransactionRefusal::of_the_operation(
                        operation_index,
                        what_a_graph_action_names(&operation),
                        GraphRequestRefusal::from(refusal),
                    )
                })?;
            let comp = found.comp().map(|comp| CompAnOperationNames {
                comp,
                levels_reaching_it: found.placements.len(),
            });
            let operation = found.placements.into_iter().rev().fold(
                operation.map_comp(|_| found.project),
                |operation, placing| operation.under_the_placement(placing),
            );
            Ok((operation, found.project_id, comp))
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

/// A comp or an open project a caller named, found among the projects the runtime holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CompOrProjectFound {
    named: GraphEditComp,
    /// The asset of the project.
    pub(crate) project: Uuid,
    /// The id the runtime holds the project under, loaded or only recorded.
    pub(crate) project_id: String,
    /// The level the project's root reaches the comp through: the asset of the top-level comp,
    /// then each node placing the next comp, nearest first, under the UUID it is drawn under in
    /// that top-level comp. Empty when the project itself is named.
    pub(crate) placements: Vec<Uuid>,
}

impl CompOrProjectFound {
    /// The comp named, `None` when the project itself is.
    pub(crate) fn comp(&self) -> Option<Uuid> {
        match &self.named {
            _ if self.placements.is_empty() => None,
            GraphEditComp::CompAsset(comp) => Some(*comp),
            GraphEditComp::CompOfTheProject { comp_asset, .. } => Some(*comp_asset),
            GraphEditComp::ProjectId(_) => None,
        }
    }
}

/// Why a name reaches no comp, or more than one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NoOneCompIsNamed {
    refusal_code: ControlOperationRefusalCode,
    runtime_words: String,
}

impl NoOneCompIsNamed {
    fn not_found(runtime_words: String) -> Self {
        Self {
            refusal_code: ControlOperationRefusalCode::CompNotFound,
            runtime_words,
        }
    }

    /// Whether the name is one two open projects answer to.
    pub(crate) fn names_more_than_one_comp(&self) -> bool {
        self.refusal_code == ControlOperationRefusalCode::Refused
    }

    /// The refusal of the call of `action_name` naming it.
    pub(crate) fn of_the_call(self, action_name: &str) -> ControlOperationRefusal {
        ControlOperationRefusal::coded(
            RefusalCodeAndPlace::coded(self.refusal_code),
            format!("{action_name} failed: {}", self.runtime_words),
        )
    }
}

impl From<NoOneCompIsNamed> for GraphRequestRefusal {
    fn from(refusal: NoOneCompIsNamed) -> Self {
        Self::coded(
            RefusalCodeAndPlace::coded(refusal.refusal_code),
            refusal.runtime_words,
        )
    }
}

/// The projects one listing of the runtime's projects holds.
pub(crate) struct ProjectsTheRuntimeHolds<'listed> {
    listings: &'listed [OpenProjectListing],
}

impl<'listed> ProjectsTheRuntimeHolds<'listed> {
    pub(crate) fn listed_in(listings: &'listed [OpenProjectListing]) -> Self {
        Self { listings }
    }

    /// The comp or project `named` names, at any depth: a project id the project it names, a
    /// comp's UUID the one open project holding it, and the two together the comp of that
    /// project. Refused when nothing the runtime holds goes by the name, and when two open
    /// projects hold the comp, naming what it holds.
    pub(crate) fn the_comp_or_project_named(
        &self,
        named: &GraphEditComp,
    ) -> Result<CompOrProjectFound, NoOneCompIsNamed> {
        match named {
            GraphEditComp::ProjectId(project_id) => self
                .the_location_of(project_id)
                .map(|project_location| CompOrProjectFound {
                    named: named.clone(),
                    project: project_location.comp_asset,
                    project_id: project_id.clone(),
                    placements: Vec::new(),
                })
                .ok_or_else(|| {
                    NoOneCompIsNamed::not_found(the_words_of_a_project_id_no_comp_is_held_under(
                        project_id,
                        self.listings,
                    ))
                }),
            GraphEditComp::CompOfTheProject {
                project_id,
                comp_asset,
            } => {
                let listing = self
                    .listings
                    .iter()
                    .find(|listing| {
                        listing.project_id == *project_id && listing.project_location.is_some()
                    })
                    .ok_or_else(|| {
                        NoOneCompIsNamed::not_found(
                            the_words_of_a_project_id_no_comp_is_held_under(
                                project_id,
                                self.listings,
                            ),
                        )
                    })?;
                the_project_itself_or_its_comp(listing, *comp_asset, named).ok_or_else(|| {
                    NoOneCompIsNamed::not_found(format!(
                        "the project `{project_id}` holds no comp {comp_asset}; `list_comps` \
                         answers the ones it holds"
                    ))
                })
            }
            GraphEditComp::CompAsset(comp_asset) => self
                .the_one_project_holding(*comp_asset, named)?
                .ok_or_else(|| {
                    NoOneCompIsNamed::not_found(the_words_of_a_comp_asset_no_comp_runs(
                        *comp_asset,
                        self.listings,
                    ))
                }),
        }
    }

    /// The comp or project `named` names, as [`Self::the_comp_or_project_named`] finds it, for a
    /// call made on the graph of a project or of a comp it places at its top level: the
    /// project's asset, the id it runs under, and the comp when one is named. A comp placed
    /// inside another is refused as one the runtime does not hold.
    pub(crate) fn the_comp_or_the_comp_named(
        &self,
        named: &GraphEditComp,
    ) -> Result<(Uuid, String, Option<Uuid>), NoOneCompIsNamed> {
        let found = self.the_comp_or_project_named(named)?;
        match found.comp() {
            Some(comp) if found.placements.len() > 1 => Err(NoOneCompIsNamed::not_found(
                the_words_of_a_comp_asset_no_comp_runs(comp, self.listings),
            )),
            comp => Ok((found.project, found.project_id, comp)),
        }
    }

    /// Where the project listed under the project id `project_id` lives, when it is listed with a
    /// location.
    pub(crate) fn the_location_of(&self, project_id: &str) -> Option<&'listed ProjectLocation> {
        the_location_of_the_project_listed_as(self.listings, project_id)
    }

    /// The one project holding the comp `comp_asset`, or being it: among the loaded projects,
    /// and among those only recorded when no loaded one does. Refused when two do, each in a
    /// folder of its own.
    fn the_one_project_holding(
        &self,
        comp_asset: Uuid,
        named: &GraphEditComp,
    ) -> Result<Option<CompOrProjectFound>, NoOneCompIsNamed> {
        for loaded in [true, false] {
            let mut folders = HashSet::new();
            let mut holding: Vec<CompOrProjectFound> = self
                .listings
                .iter()
                .filter(|listing| listing.node_count.is_some() == loaded)
                .filter_map(|listing| {
                    let folder = &listing.project_location.as_ref()?.project_directory;
                    let found = the_project_itself_or_its_comp(listing, comp_asset, named)?;
                    folders.insert(folder).then_some(found)
                })
                .collect();
            if holding.len() > 1 {
                return Err(NoOneCompIsNamed {
                    refusal_code: ControlOperationRefusalCode::Refused,
                    runtime_words: format!(
                        "more than one project the runtime holds has the comp {comp_asset}: {}; \
                         name the comp of one of them as `<project id>/<comp UUID>`, such as \
                         `{}/{comp_asset}`",
                        sorted_and_joined_or_none(
                            holding
                                .iter()
                                .map(|found| format!("`{}`", found.project_id))
                                .collect()
                        ),
                        holding[0].project_id,
                    ),
                });
            }
            if let Some(found) = holding.pop() {
                return Ok(Some(found));
            }
        }
        Ok(None)
    }
}

/// The project `listing` lists when `asset` is its own, or the comp `asset` it places, at its
/// top level or inside another of its comps at any depth.
fn the_project_itself_or_its_comp(
    listing: &OpenProjectListing,
    asset: Uuid,
    named: &GraphEditComp,
) -> Option<CompOrProjectFound> {
    let location = listing.project_location.as_ref()?;
    let placements = if location.comp_asset == asset {
        Vec::new()
    } else if location.comp_asset == location.project {
        the_level_reaching_the_comp(location, asset)?
    } else {
        return None;
    };
    Some(CompOrProjectFound {
        named: named.clone(),
        project: location.comp_asset,
        project_id: listing.project_id.clone(),
        placements,
    })
}

/// The level the root of the project at `location` reaches the comp `comp` through, as
/// [`CompOrProjectFound::placements`] holds it.
fn the_level_reaching_the_comp(location: &ProjectLocation, comp: Uuid) -> Option<Vec<Uuid>> {
    let top_level: Vec<Uuid> = streamlib_project_repository::the_top_level_comp_documents(
        &location.project_directory,
        location.project,
    )
    .ok()?
    .iter()
    .map(|top_level| top_level.comp_asset(location.project))
    .collect();
    if top_level.contains(&comp) {
        return Some(vec![comp]);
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
    // Each comp to look in, the level reaching it as drawn, and the own UUID of each node
    // placing a comp on the way, below the top-level comp.
    let mut to_visit: std::collections::VecDeque<(Uuid, Vec<Uuid>, Vec<Uuid>)> = top_level
        .into_iter()
        .map(|asset| (asset, vec![asset], Vec::new()))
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
                return Some(reaching_it);
            }
            let mut own_placing_nodes = own_placing_nodes.clone();
            own_placing_nodes.push(placing_node);
            to_visit.push_back((placed, reaching_it, own_placing_nodes));
        }
    }
    None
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

/// Why no comp runs the comp asset `comp_asset`, naming the asset of each project `listings`
/// lists with a location, with the id the runtime holds it under.
fn the_words_of_a_comp_asset_no_comp_runs(
    comp_asset: Uuid,
    listings: &[OpenProjectListing],
) -> String {
    format!(
        "no comp the runtime holds runs the comp asset {comp_asset}; the comp assets it \
         holds are: {}",
        sorted_and_joined_or_none(
            listings
                .iter()
                .filter_map(|listing| {
                    let project_location = listing.project_location.as_ref()?;
                    Some(format!(
                        "{} (project `{}`)",
                        project_location.comp_asset, listing.project_id
                    ))
                })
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
