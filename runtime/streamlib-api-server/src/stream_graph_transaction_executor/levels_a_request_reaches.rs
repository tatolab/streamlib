// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The level of placed comps a graph edit reaches, and the placement it reaches it through.

use super::*;

impl StreamGraphTransactionExecutor<'_> {
    /// `placement`, a loaded stream an edit of the project's streams can reach through a
    /// placement, with a batch of graph edits opened on it, its graph staged as it stands.
    pub(super) fn a_placement_with_its_batch_open(
        &self,
        placement: LoadedStreamHoldingAStreamFragment,
        project_repository: Option<&ProjectRepository>,
    ) -> Result<StreamATransactionEdits, GraphTransactionRefusal> {
        let staged_graph = self.the_graph_document_of_a_loaded_stream_as_it_stands(
            project_repository,
            &placement.stream_location,
            placement.stream_operations.as_ref(),
        )?;
        StreamATransactionEdits::new(
            placement.stream_operations,
            placement.stream_location,
            staged_graph,
        )
        .map_err(GraphTransactionRefusal::of_the_whole_transaction)
    }

    /// Whether the level `request`, an action on the loaded stream `project_id`, edits holds, as
    /// the transaction has staged it, the node at each end of the link the request names, each
    /// named by its UUID and neither by the `as` of a node this transaction adds.
    pub(super) fn the_level_holds_both_ends_of_the_link_the_request_names(
        &self,
        request: &StreamGraphAction,
        project_id: &str,
        staged: &WhatTheTransactionHasStaged<'_>,
    ) -> bool {
        let (StreamGraphAction::Connect { source, target, .. }
        | StreamGraphAction::Disconnect { source, target, .. }) = request
        else {
            return false;
        };
        let Ok(reached) = self.the_level_a_request_reaches(
            project_id,
            request.level(),
            &staged.streams,
            &staged.staged_graph_of_each_stream_not_running,
            staged.project_repository,
        ) else {
            return false;
        };
        let Ok(level_as_drawn) = reached.the_document_as_drawn() else {
            return false;
        };
        the_level_holds_both_ends_by_uuid(&level_as_drawn, source, target, &staged.node_by_label)
    }

    /// The level of the loaded stream `project_id` that `level`, a path of placed streams,
    /// reaches, as the transaction has staged each document on the way.
    pub(super) fn the_level_a_request_reaches(
        &self,
        project_id: &str,
        level: &[Uuid],
        streams: &BTreeMap<String, StreamATransactionEdits>,
        staged_graph_of_each_stream_not_running: &BTreeMap<Uuid, StreamGraphDocument>,
        project_repository: Option<&ProjectRepository>,
    ) -> Result<StreamGraphLevelOfAPlacedStream, GraphRequestRefusal> {
        let stream = streams
            .get(project_id)
            .ok_or_else(|| format!("project `{project_id}` is not loaded"))?;
        the_level_reached(
            stream.staged_graph.clone(),
            stream.stream_location.stream_asset,
            level,
            &|placed_stream| {
                let Some(project_repository) = project_repository else {
                    // A comp the open project's root places runs at a top level of its own, so a
                    // live edit there reads the comp's document as it sits in the project.
                    return the_document_of_a_comp_of_the_open_project(stream, placed_stream)
                        .ok_or_else(|| {
                            format!(
                                "an edit inside a placed stream is refused live: {DOCUMENTS_FIRST}"
                            )
                            .into()
                        });
                };
                the_staged_graph_of_the_stream(
                    placed_stream,
                    streams,
                    staged_graph_of_each_stream_not_running,
                    project_repository,
                )
            },
        )
    }
}

/// The document of the comp `comp` the open project `stream` runs places at its root, as it sits
/// in the project; `None` for a stream that is no open project, or a comp it does not place.
pub(super) fn the_document_of_a_comp_of_the_open_project(
    stream: &StreamATransactionEdits,
    comp: Uuid,
) -> Option<StreamGraphDocument> {
    let location = &stream.stream_location;
    if location.stream_asset != location.project || stream.staged_graph.node(comp).is_err() {
        return None;
    }
    streamlib_project_repository::the_top_level_stream_documents(
        &location.project_directory,
        location.project,
    )
    .ok()?
    .into_iter()
    .find(|comp_document| comp_document.stream_asset(location.project) == comp)
    .and_then(|comp_document| {
        let bytes = comp_document.bytes.ok()?;
        StreamGraphDocument::from_value(serde_json::from_slice(&bytes).ok()?).ok()
    })
}

/// The level `level` of placed streams reaches from `document`, the graph document of the
/// stream asset `stream`, each placed stream's document as `document_of_the_stream` reads it;
/// refused as that read refuses, or as the path refuses.
pub(super) fn the_level_reached(
    document: StreamGraphDocument,
    stream: Uuid,
    level: &[Uuid],
    document_of_the_stream: &dyn Fn(Uuid) -> Result<StreamGraphDocument, GraphRequestRefusal>,
) -> Result<StreamGraphLevelOfAPlacedStream, GraphRequestRefusal> {
    let kept = std::cell::RefCell::new(None);
    document
        .the_level_a_path_of_placed_streams_reaches(stream, level, &mut |placed_stream| {
            document_of_the_stream(placed_stream).map_err(|refusal| refusal.words_kept_in(&kept))
        })
        .map_err(|why| GraphRequestRefusal::kept_in_or(&kept, why))
}
