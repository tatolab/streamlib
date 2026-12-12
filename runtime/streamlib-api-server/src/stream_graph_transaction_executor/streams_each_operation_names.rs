// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The stream each operation of a transaction names, by its stream id or its stream asset's
//! UUID, read from one listing of the streams the runtime holds as the stream asset history
//! records and the stream the operation applies to.

use streamlib::sdk::runtime::StreamListing;

use super::*;

impl StreamGraphTransactionExecutor<'_> {
    /// The stream asset each of `operations` names, in order, as the project's change feed
    /// keeps a refusal of them under: a comp's asset names the open project placing it, any
    /// other stream asset's UUID names itself, and a stream id the asset of the stream the
    /// runtime holds under it; a stream id it holds no stream under names none.
    pub(crate) fn the_stream_assets_the_operations_name(
        &self,
        operations: &[StreamGraphAction<GraphEditStream>],
    ) -> Vec<Uuid> {
        let listings = self.operations_on_the_loaded_streams.list_streams();
        let streams = StreamsTheRuntimeHolds::listed_in(&listings);
        operations
            .iter()
            .filter_map(|operation| match operation.stream() {
                GraphEditStream::StreamAsset(stream_asset) => Some(
                    streams
                        .the_open_project_placing_the_comp(*stream_asset)
                        .map(|(project, _)| project)
                        .or_else(|| {
                            streams
                                .the_open_project_placing_the_comp_inside_another(*stream_asset)
                                .map(|(project, _, _)| project)
                        })
                        .unwrap_or(*stream_asset),
                ),
                GraphEditStream::StreamId(stream_id) => {
                    the_location_of_the_stream_listed_as(&listings, stream_id)
                        .map(|stream_location| stream_location.stream_asset)
                }
            })
            .collect()
    }
}

/// The location of the stream `listings` lists under the stream id `stream_id`, when it lists
/// one with a location.
fn the_location_of_the_stream_listed_as<'listed>(
    listings: &'listed [StreamListing],
    stream_id: &str,
) -> Option<&'listed StreamLocation> {
    listings
        .iter()
        .find(|listing| listing.stream_id == stream_id)
        .and_then(|listing| listing.stream_location.as_ref())
}

/// Each of `operations` to the stream asset its `stream` names, with the stream id of the
/// stream it applies to, read from `listings`, one listing of the streams the runtime holds, as
/// [`StreamsTheRuntimeHolds::the_stream_named`] reads it. A name that matches no stream is
/// refused with `stream_not_found` at its operation, naming the streams the runtime holds.
pub(super) fn the_stream_each_operation_names(
    operations: Vec<StreamGraphAction<GraphEditStream>>,
    listings: &[StreamListing],
) -> Result<Vec<(StreamGraphAction, String, Option<CompAnOperationNames>)>, GraphTransactionRefusal>
{
    let streams = StreamsTheRuntimeHolds::listed_in(listings);
    operations
        .into_iter()
        .enumerate()
        .map(|(operation_index, operation)| {
            let nested_comp = match operation.stream() {
                GraphEditStream::StreamAsset(comp) => Some(*comp),
                GraphEditStream::StreamId(_) => None,
            };
            match streams.the_stream_or_the_comp_named(operation.stream()) {
                Ok((stream_asset, stream_id, None)) => {
                    Ok((operation.map_stream(|_| stream_asset), stream_id, None))
                }
                Ok((project, stream_id, Some(comp))) => Ok((
                    operation.map_stream(|_| project).under_the_placement(comp),
                    stream_id,
                    Some(CompAnOperationNames {
                        comp,
                        levels_reaching_it: 1,
                    }),
                )),
                Err(runtime_words) => match nested_comp.and_then(|comp| {
                    streams
                        .the_open_project_placing_the_comp_inside_another(comp)
                        .map(|found| (comp, found))
                }) {
                    Some((comp, (project, stream_id, placements))) => {
                        let levels_reaching_it = placements.len();
                        let operation = placements
                            .into_iter()
                            .rev()
                            .fold(operation.map_stream(|_| project), |operation, placing| {
                                operation.under_the_placement(placing)
                            });
                        Ok((
                            operation,
                            stream_id,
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
                            RefusalCodeAndPlace::coded(ControlOperationRefusalCode::StreamNotFound),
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

/// The streams one listing of the runtime's streams holds, by stream id and by stream asset.
pub(crate) struct StreamsTheRuntimeHolds<'listed> {
    listings: &'listed [StreamListing],
    stream_id_of_each_stream_asset: HashMap<Uuid, &'listed str>,
}

impl<'listed> StreamsTheRuntimeHolds<'listed> {
    /// The streams `listings` lists; a stream asset two listings run is run by the loaded one
    /// over one only recorded.
    pub(crate) fn listed_in(listings: &'listed [StreamListing]) -> Self {
        let mut listings_loaded_last: Vec<&StreamListing> = listings.iter().collect();
        listings_loaded_last.sort_by_key(|listing| listing.node_count.is_some());
        let stream_id_of_each_stream_asset = listings_loaded_last
            .into_iter()
            .filter_map(|listing| {
                Some((
                    listing.stream_location.as_ref()?.stream_asset,
                    listing.stream_id.as_str(),
                ))
            })
            .collect();
        Self {
            listings,
            stream_id_of_each_stream_asset,
        }
    }

    /// The project whose graph places the comp `comp` at its top level, and the id it is held
    /// under, loaded or only recorded, when the runtime holds one that does.
    pub(crate) fn the_open_project_placing_the_comp(&self, comp: Uuid) -> Option<(Uuid, String)> {
        self.listings.iter().find_map(|listing| {
            let location = listing.stream_location.as_ref()?;
            if location.stream_asset != location.project {
                return None;
            }
            streamlib_project_repository::the_top_level_stream_documents(
                &location.project_directory,
                location.project,
            )
            .ok()?
            .iter()
            .any(|comp_document| comp_document.stream_asset(location.project) == comp)
            .then(|| (location.project, listing.stream_id.clone()))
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
            let location = listing.stream_location.as_ref()?;
            if location.stream_asset != location.project {
                return None;
            }
            let document_of_each_comp: HashMap<Uuid, Value> =
                streamlib_project_repository::project_stream_documents(&location.project_directory)
                    .ok()?
                    .iter()
                    .filter_map(|document| {
                        let bytes = document.bytes.as_ref().ok()?;
                        Some((
                            document.stream_asset(location.project),
                            serde_json::from_slice(bytes).ok()?,
                        ))
                    })
                    .collect();
            // Each comp to look in, the level reaching it as drawn, and the own UUID of each
            // node placing a comp on the way, below the top-level comp.
            let mut to_visit: std::collections::VecDeque<(Uuid, Vec<Uuid>, Vec<Uuid>)> =
                streamlib_project_repository::the_top_level_stream_documents(
                    &location.project_directory,
                    location.project,
                )
                .ok()?
                .iter()
                .map(|top_level| {
                    let asset = top_level.stream_asset(location.project);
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
                    let held = &node[NODE_INPUT_VALUES_KEY][STREAM_FRAGMENT_HELD_STREAM_CONFIG_KEY];
                    if node["type"] != STREAM_FRAGMENT_NODE_TYPE || held.get("from").is_some() {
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
                        return Some((location.project, listing.stream_id.clone(), reaching_it));
                    }
                    let mut own_placing_nodes = own_placing_nodes.clone();
                    own_placing_nodes.push(placing_node);
                    to_visit.push_back((placed, reaching_it, own_placing_nodes));
                }
            }
            None
        })
    }

    /// The stream `stream` names, as [`Self::the_stream_named`] finds it, with no comp; or else,
    /// for the asset of a comp an open project places at its top level, the project's asset and
    /// the id it runs under, with the comp.
    pub(crate) fn the_stream_or_the_comp_named(
        &self,
        stream: &GraphEditStream,
    ) -> Result<(Uuid, String, Option<Uuid>), String> {
        self.the_stream_named(stream)
            .map(|(stream_asset, stream_id)| (stream_asset, stream_id, None))
            .or_else(|runtime_words| match stream {
                GraphEditStream::StreamAsset(comp) => self
                    .the_open_project_placing_the_comp(*comp)
                    .map(|(project, stream_id)| (project, stream_id, Some(*comp)))
                    .ok_or(runtime_words),
                GraphEditStream::StreamId(_) => Err(runtime_words),
            })
    }

    /// Where the stream listed under the stream id `stream_id` lives, when it is listed with a
    /// location.
    pub(crate) fn the_location_of(&self, stream_id: &str) -> Option<&'listed StreamLocation> {
        the_location_of_the_stream_listed_as(self.listings, stream_id)
    }

    /// The stream asset `stream` names and the stream id of the stream it applies to: a stream
    /// id keeps the stream it names, and a stream asset's UUID takes the stream running it. The
    /// words of why, naming the streams the runtime holds, when it matches none.
    pub(crate) fn the_stream_named(
        &self,
        stream: &GraphEditStream,
    ) -> Result<(Uuid, String), String> {
        match stream {
            GraphEditStream::StreamId(stream_id) => {
                the_location_of_the_stream_listed_as(self.listings, stream_id)
                    .map(|stream_location| (stream_location.stream_asset, stream_id.clone()))
                    .ok_or_else(|| {
                        the_words_of_a_stream_id_no_stream_is_held_under(stream_id, self.listings)
                    })
            }
            GraphEditStream::StreamAsset(stream_asset) => self
                .stream_id_of_each_stream_asset
                .get(stream_asset)
                .map(|stream_id| (*stream_asset, (*stream_id).to_owned()))
                .ok_or_else(|| {
                    the_words_of_a_stream_asset_no_stream_runs(
                        *stream_asset,
                        &self.stream_id_of_each_stream_asset,
                    )
                }),
        }
    }
}

/// Why the stream id `stream_id` names no stream, naming each stream `listings` lists with a
/// location, the streams the runtime holds.
fn the_words_of_a_stream_id_no_stream_is_held_under(
    stream_id: &str,
    listings: &[StreamListing],
) -> String {
    format!(
        "the runtime holds no stream `{stream_id}`; the streams it holds are: {}",
        sorted_and_joined_or_none(
            listings
                .iter()
                .filter(|listing| listing.stream_location.is_some())
                .map(|listing| format!("`{}`", listing.stream_id))
                .collect()
        )
    )
}

/// Why no stream runs the stream asset `stream_asset`, naming each stream asset of
/// `stream_id_of_each_stream_asset` with the stream running it.
fn the_words_of_a_stream_asset_no_stream_runs(
    stream_asset: Uuid,
    stream_id_of_each_stream_asset: &HashMap<Uuid, &str>,
) -> String {
    format!(
        "no stream the runtime holds runs the stream asset {stream_asset}; the stream assets it \
         holds are: {}",
        sorted_and_joined_or_none(
            stream_id_of_each_stream_asset
                .iter()
                .map(|(stream_asset, stream_id)| format!("{stream_asset} (stream `{stream_id}`)"))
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
