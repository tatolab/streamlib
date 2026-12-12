// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::path::Path;

use serde_json::{Value, json};
use uuid::Uuid;

use crate::NODE_INPUT_VALUES_KEY;
use crate::TatolabProjectFile;
use crate::project_asset::{
    GRAPH_DOCUMENT_FILE_SUFFIX, ProjectRelativeAssetPath, project_files_ending_with,
};
use crate::project_repository_refusal::ProjectRepositoryRefusal;
use crate::stream_graph_document::{
    STREAM_FRAGMENT_HELD_STREAM_CONFIG_KEY, STREAM_FRAGMENT_NODE_TYPE,
};

/// The top-level key of a graph document that holds its stream asset's UUID.
pub const STREAM_DOCUMENT_ASSET_KEY: &str = "asset";
/// The key a graph document writes the name its stream asset is shown under at.
pub const STREAM_DOCUMENT_DISPLAY_NAME_KEY: &str = "display_name";

/// One stream asset's graph document as it sits in its project: its path and its bytes, or why
/// they do not read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectStreamDocument {
    /// Where the document sits in the project: `comps/main.comp.json`.
    pub path: ProjectRelativeAssetPath,
    /// The document's bytes, as read, or why they do not read.
    pub bytes: Result<Vec<u8>, String>,
}

impl ProjectStreamDocument {
    /// The stream's name: the document's file name without `.comp.json`.
    pub fn stream_name(&self) -> &str {
        self.path.stream_name()
    }

    /// The name the stream is shown under: the one its document writes, or, while it writes
    /// none it can be read by, its [`Self::stream_name`].
    pub fn display_name(&self) -> String {
        self.bytes
            .as_ref()
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok())
            .and_then(|document| {
                document
                    .get(STREAM_DOCUMENT_DISPLAY_NAME_KEY)
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| self.stream_name().to_owned())
    }

    /// The stream asset's UUID the document holds under `asset`, or why it holds none.
    pub fn asset_written_in_it(&self) -> Result<Uuid, String> {
        let bytes = self
            .bytes
            .as_ref()
            .map_err(|not_read| format!("the graph document does not read: {not_read}"))?;
        let document: Value = serde_json::from_slice(bytes)
            .map_err(|not_parsed| format!("the graph document does not parse: {not_parsed}"))?;
        let written = document
            .get(STREAM_DOCUMENT_ASSET_KEY)
            .and_then(Value::as_str)
            .ok_or_else(|| {
                format!(
                    "the graph document holds no `{STREAM_DOCUMENT_ASSET_KEY}`, the UUID of its \
                     stream asset"
                )
            })?;
        Uuid::parse_str(written).map_err(|not_a_uuid| {
            format!("the graph document's `{STREAM_DOCUMENT_ASSET_KEY}` `{written}` is not a UUID: {not_a_uuid}")
        })
    }

    /// The stream asset's UUID: the one the document holds, or, while it holds none it can be
    /// read by, one derived from `project` and the document's path, so the stream still has an
    /// identity to be recorded failed under.
    pub fn stream_asset(&self, project: Uuid) -> Uuid {
        self.asset_written_in_it()
            .unwrap_or_else(|_| Uuid::new_v5(&project, self.path.as_str().as_bytes()))
    }
}

/// The key a project's root graph document is marked with.
pub const PROJECT_ROOT_GRAPH_DOCUMENT_KEY: &str = "project_root";

/// Where an open project's root graph document would sit, were it written: no file holds it.
pub const PROJECT_ROOT_GRAPH_DOCUMENT_PATH: &str = "project.comp.json";

/// The key a graph document names the clock it runs on under: a project's root carries the
/// project's clock there, and a comp's own document names none.
pub const STREAM_DOCUMENT_CLOCK_KEY: &str = "clock";

/// The graph document an open project runs, which no file holds: the project's UUID as its
/// asset, its name as the name it is shown under, its clock as the clock it runs on, and one node placing each comp of `top_level_stream_documents`, in their order, under
/// the comp's name and its asset's UUID, with no link between them.
pub fn the_project_root_graph_document(
    project_file: &TatolabProjectFile,
    project_directory: &Path,
    top_level_stream_documents: &[ProjectStreamDocument],
) -> Value {
    let project = project_file.project;
    let (comps_that_read, comps_that_do_not_read) =
        the_top_level_comps_that_read(project_directory, top_level_stream_documents);
    let placing_nodes: Vec<Value> = comps_that_read
        .iter()
        .map(|stream_document| {
            let stream_asset = stream_document.stream_asset(project).to_string();
            json!({
                "id": stream_asset,
                "name": stream_document.stream_name(),
                "type": STREAM_FRAGMENT_NODE_TYPE,
                (NODE_INPUT_VALUES_KEY): {
                    (STREAM_FRAGMENT_HELD_STREAM_CONFIG_KEY): { (STREAM_DOCUMENT_ASSET_KEY): stream_asset },
                },
            })
        })
        .collect();
    let mut root = json!({
        (STREAM_DOCUMENT_ASSET_KEY): project.to_string(),
        (STREAM_DOCUMENT_DISPLAY_NAME_KEY): project_file.name,
        (PROJECT_ROOT_GRAPH_DOCUMENT_KEY): true,
        "nodes": placing_nodes,
        "links": [],
    });
    if let Some(clock) = project_file.clock {
        root[STREAM_DOCUMENT_CLOCK_KEY] =
            serde_json::to_value(clock).expect("a clock spec writes as JSON");
    }
    if !comps_that_do_not_read.is_empty() {
        root[PROJECT_ROOT_COMPS_THAT_DO_NOT_READ_KEY] =
            serde_json::to_value(comps_that_do_not_read).expect("a comp left out writes as JSON");
    }
    root
}

/// The key a project's root graph document names each top-level comp it leaves out under,
/// since its document does not read.
pub const PROJECT_ROOT_COMPS_THAT_DO_NOT_READ_KEY: &str = "comps_that_do_not_read";

pub use streamlib_runtime_client_contract::local_api_wire_contract::CompThatDoesNotRead;

/// Each of `top_level_stream_documents`, the top-level comps of the project at
/// `project_directory`, whose document reads, with each placed comp it holds; and each whose
/// document does not, with why.
pub fn the_top_level_comps_that_read<'documents>(
    project_directory: &Path,
    top_level_stream_documents: &'documents [ProjectStreamDocument],
) -> (
    Vec<&'documents ProjectStreamDocument>,
    Vec<CompThatDoesNotRead>,
) {
    let mut comps_that_read = Vec::new();
    let mut comps_that_do_not_read = Vec::new();
    for comp in top_level_stream_documents {
        match why_a_comps_document_does_not_read(project_directory, comp) {
            None => comps_that_read.push(comp),
            Some(why) => comps_that_do_not_read.push(CompThatDoesNotRead {
                comp: comp.stream_name().to_owned(),
                why: format!("its graph document `{}` {why}", comp.path),
            }),
        }
    }
    (comps_that_read, comps_that_do_not_read)
}

/// Why the document of `comp`, a comp of the project at `project_directory`, does
/// not read; `None` when it reads, each placed comp it holds included.
fn why_a_comps_document_does_not_read(
    project_directory: &Path,
    comp: &ProjectStreamDocument,
) -> Option<String> {
    let bytes = match &comp.bytes {
        Ok(bytes) => bytes,
        Err(not_read) => return Some(format!("does not read: {not_read}")),
    };
    let document: Value = match serde_json::from_slice(bytes) {
        Ok(document) => document,
        Err(not_parsed) => return Some(format!("does not parse: {not_parsed}")),
    };
    if let Err(why) = comp.asset_written_in_it() {
        return Some(format!("names no comp asset: {why}"));
    }
    if document.get(STREAM_DOCUMENT_CLOCK_KEY).is_some() {
        return Some(format!(
            "names a `{STREAM_DOCUMENT_CLOCK_KEY}`, which a comp never names: every comp runs \
             on its project's clock, which `{}` names as `{STREAM_DOCUMENT_CLOCK_KEY}`",
            crate::PROJECT_FILE_NAME
        ));
    }
    for key in ["nodes", "links"] {
        if let Some(value) = document.get(key)
            && !value.is_array()
        {
            return Some(format!("does not load: its `{key}` is not a list"));
        }
    }
    if document.get("nodes").is_none() {
        return Some("does not load: it holds no `nodes`".to_owned());
    }
    crate::graph_document_as_its_project_reads_it(
        project_directory,
        &document,
        &crate::StreamDocumentsAnEditStaged::default(),
    )
    .err()
    .map(|not_resolved| format!("holds a placed comp that does not load: {not_resolved}"))
}

impl ProjectStreamDocument {
    /// The root graph document of `project`, as [`the_project_root_graph_document`] makes it,
    /// at [`PROJECT_ROOT_GRAPH_DOCUMENT_PATH`].
    pub fn project_root(
        project_file: &TatolabProjectFile,
        project_directory: &Path,
        top_level_stream_documents: &[ProjectStreamDocument],
    ) -> Self {
        let document = the_project_root_graph_document(
            project_file,
            project_directory,
            top_level_stream_documents,
        );
        Self {
            path: ProjectRelativeAssetPath::parse(PROJECT_ROOT_GRAPH_DOCUMENT_PATH)
                .expect("the project root's path is a project-relative asset path"),
            bytes: Ok(serde_json::to_vec(&document).expect("a JSON value writes")),
        }
    }

    /// Whether this is an open project's root graph document, which no file holds.
    pub fn is_the_project_root(&self) -> bool {
        self.path.as_str() == PROJECT_ROOT_GRAPH_DOCUMENT_PATH
    }
}

/// The graph document of each top-level comp of the project `project` at `project_directory`,
/// sorted by path: each one no other graph document of the project places.
pub fn the_top_level_stream_documents(
    project_directory: &Path,
    project: Uuid,
) -> Result<Vec<ProjectStreamDocument>, ProjectRepositoryRefusal> {
    Ok(the_top_level_ones_of(
        project_stream_documents(project_directory)?,
        project,
    ))
}

/// Each of `stream_documents`, the graph documents of the project `project`, that no other of
/// them places.
pub fn the_top_level_ones_of(
    mut stream_documents: Vec<ProjectStreamDocument>,
    project: Uuid,
) -> Vec<ProjectStreamDocument> {
    let placed_by_another =
        crate::stream_assets_another_stream_of_the_project_places(&stream_documents);
    stream_documents.retain(|stream_document| {
        !placed_by_another.contains(&stream_document.stream_asset(project))
    });
    stream_documents
}

/// The folder an earlier runtime kept a project's graph documents in, as streams; a project
/// that still holds it is refused.
pub(crate) const RETIRED_STREAMS_DIRECTORY: &str = "streams";

/// Every comp's graph document in the project at `project_directory`, sorted by path; a
/// document that does not read is kept with why, so the others still load. Refused for a
/// project that still holds a `streams` folder.
pub fn project_stream_documents(
    project_directory: &Path,
) -> Result<Vec<ProjectStreamDocument>, ProjectRepositoryRefusal> {
    if project_directory.join(RETIRED_STREAMS_DIRECTORY).is_dir() {
        return Err(ProjectRepositoryRefusal::HoldsRetiredStreams {
            project_directory: project_directory.to_owned(),
        });
    }
    let mut stream_documents = Vec::new();
    for relative_path in project_files_ending_with(project_directory, GRAPH_DOCUMENT_FILE_SUFFIX)? {
        let path = ProjectRelativeAssetPath::parse(&relative_path)?;
        let bytes = std::fs::read(path.on_disk_under(project_directory))
            .map_err(|not_read| not_read.to_string());
        stream_documents.push(ProjectStreamDocument { path, bytes });
    }
    Ok(stream_documents)
}

#[cfg(test)]
mod tests {
    use super::*;
    use streamlib_runtime_client_contract::process_umask_kept_from_iceoryx2_listener_binds::create_directory_and_its_missing_parents_at_the_process_umask;

    fn document_at(path: &str, bytes: &str) -> ProjectStreamDocument {
        ProjectStreamDocument {
            path: ProjectRelativeAssetPath::parse(path).unwrap(),
            bytes: Ok(bytes.as_bytes().to_vec()),
        }
    }

    #[test]
    fn a_document_names_its_stream_asset_and_its_stream() {
        let asset = Uuid::new_v4();
        let document = document_at(
            "comps/arm-control.comp.json",
            &format!("{{\"asset\": \"{asset}\", \"nodes\": []}}"),
        );
        assert_eq!(document.stream_name(), "arm-control");
        assert_eq!(document.asset_written_in_it(), Ok(asset));
        assert_eq!(document.stream_asset(Uuid::new_v4()), asset);
    }

    #[test]
    fn a_document_holding_no_readable_asset_still_has_one_stable_identity() {
        let project = Uuid::new_v4();
        for unreadable in ["{", "{\"nodes\": []}", "{\"asset\": \"not-a-uuid\"}"] {
            let document = document_at("comps/main.comp.json", unreadable);
            assert!(document.asset_written_in_it().is_err(), "{unreadable}");
            assert_eq!(
                document.stream_asset(project),
                document_at("comps/main.comp.json", "[]").stream_asset(project)
            );
        }
        assert_ne!(
            document_at("comps/main.comp.json", "{").stream_asset(project),
            document_at("comps/other.comp.json", "{").stream_asset(project)
        );
    }

    #[test]
    fn a_document_that_does_not_read_says_why_and_keeps_a_stable_identity() {
        let project = Uuid::new_v4();
        let unread = ProjectStreamDocument {
            path: ProjectRelativeAssetPath::parse("comps/main.comp.json").unwrap(),
            bytes: Err("Permission denied (os error 13)".to_owned()),
        };
        let why = unread.asset_written_in_it().unwrap_err();
        assert!(why.contains("does not read"), "{why}");
        assert_eq!(
            unread.stream_asset(project),
            document_at("comps/main.comp.json", "{").stream_asset(project)
        );
    }

    #[test]
    fn the_project_scan_finds_every_document_outside_what_the_runtime_keeps() {
        let project_directory = tempfile::tempdir().unwrap();
        for path in [
            "comps/main.comp.json",
            "comps/nested/second.comp.json",
            ".tatolab/hidden.comp.json",
            "node_modules/skipped.comp.json",
            "comps/notes.json",
        ] {
            let on_disk = project_directory.path().join(path);
            create_directory_and_its_missing_parents_at_the_process_umask(
                on_disk.parent().unwrap(),
            )
            .unwrap();
            std::fs::write(on_disk, "{}").unwrap();
        }
        let found: Vec<String> = project_stream_documents(project_directory.path())
            .unwrap()
            .into_iter()
            .map(|document| document.path.to_string())
            .collect();
        assert_eq!(
            found,
            ["comps/main.comp.json", "comps/nested/second.comp.json"]
        );
    }

    #[test]
    fn a_project_holding_a_streams_folder_is_refused_saying_streams_are_no_longer_supported() {
        let project_directory = tempfile::tempdir().unwrap();
        let retired = project_directory.path().join("streams");
        create_directory_and_its_missing_parents_at_the_process_umask(&retired).unwrap();
        std::fs::write(retired.join("main.graph.json"), "{}").unwrap();

        let refusal = project_stream_documents(project_directory.path())
            .expect_err("a project holding streams is refused")
            .to_string();

        assert!(
            refusal.contains("streams are no longer supported")
                && refusal.contains("comps/<name>.comp.json"),
            "{refusal}"
        );
    }
}
