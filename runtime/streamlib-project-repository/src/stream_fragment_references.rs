// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};
use streamlib_node_schema::{IMPORT_FOLDER_OF_A_NODE_TYPE_SEPARATOR, NodeClassImportPath};
use uuid::Uuid;

use crate::project_file::TatolabProjectFile;
use crate::project_import_folders::the_folder_of_an_import;
use crate::project_stream_document::PROJECT_ROOT_GRAPH_DOCUMENT_KEY;
use crate::project_stream_document::{ProjectStreamDocument, project_stream_documents};
use crate::project_views::{
    retype_each_node_at_every_level, the_type_of_each_view_placed_by_its_folder,
};
use crate::stream_document_upgrade::{NODE_INPUT_VALUES_KEY, stream_document_in_the_current_shape};
use crate::stream_graph_document::{
    STREAM_FRAGMENT_HELD_STREAM_CONFIG_KEY, STREAM_FRAGMENT_NODE_TYPE,
    asset_references_made_references_into_the_import, node_uuid_of, uuid_placed_under,
};
use crate::stream_graph_placed_stream_ports::{
    PortsAPlacedStreamDeclares, each_end_on_a_placing_node_renamed,
    each_link_onto_a_placed_stream_named_by_its_port,
    the_refusal_of_an_interface_node_the_placed_stream_does_not_hold,
    with_the_nodes_and_links_of_the_level,
};

/// The keys of a held stream's graph document a stream fragment places: its graph.
const KEYS_OF_A_HELD_STREAM_A_FRAGMENT_PLACES: [&str; 4] = ["nodes", "links", "groups", "studio"];

/// The stream asset of each of `stream_documents` that another of them places, at any level, by
/// a stream fragment naming no `from`: a stream of the same project, which runs only inside the
/// streams placing it. A document that does not read places nothing.
pub fn stream_assets_another_stream_of_the_project_places(
    stream_documents: &[ProjectStreamDocument],
) -> BTreeSet<Uuid> {
    let mut placed_stream_assets = BTreeSet::new();
    for stream_document in stream_documents {
        let Some(document) = stream_document
            .bytes
            .as_ref()
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok())
            .map(stream_document_in_the_current_shape)
        else {
            continue;
        };
        let placing_stream_asset = stream_document.asset_written_in_it().ok();
        let mut placed_by_this_stream = BTreeSet::new();
        each_stream_of_the_project_the_level_places(&document, &mut placed_by_this_stream);
        placed_stream_assets.extend(
            placed_by_this_stream
                .into_iter()
                .filter(|placed| Some(*placed) != placing_stream_asset),
        );
    }
    placed_stream_assets
}

/// The stream asset of each stream of the same project `graph_document` places, at any level,
/// by a stream fragment naming no `from`.
pub fn stream_assets_of_the_project_a_graph_document_places(
    graph_document: &Value,
) -> BTreeSet<Uuid> {
    let mut placed = BTreeSet::new();
    each_stream_of_the_project_the_level_places(graph_document, &mut placed);
    placed
}

fn each_stream_of_the_project_the_level_places(level: &Value, placed: &mut BTreeSet<Uuid>) {
    for node in level
        .get("nodes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if node.get("type").and_then(Value::as_str) == Some(STREAM_FRAGMENT_NODE_TYPE) {
            let held_stream = &node[NODE_INPUT_VALUES_KEY][STREAM_FRAGMENT_HELD_STREAM_CONFIG_KEY];
            if held_stream.get("from").is_none()
                && let Some(stream_asset) = held_stream
                    .get("asset")
                    .and_then(Value::as_str)
                    .and_then(|asset| Uuid::parse_str(asset).ok())
            {
                placed.insert(stream_asset);
            }
        } else if let Some(fragment) = node.get("fragment") {
            each_stream_of_the_project_the_level_places(fragment, placed);
        }
    }
}

/// `graph_document`, a stream of the project at `project_directory`, with each stream fragment
/// it holds, `{"stream": {"asset", "from"?}}`, given the graph of the stream it names as its
/// `fragment`: read from this project, or from the import `from` names, as its document is on
/// disk now, or as an edit staged it when `stream_documents_an_edit_staged` holds it, and
/// resolved in turn. Each node and group the fragment places takes the UUID
/// UUIDv5(fragment node's UUID, its own UUID), each asset reference into an import names
/// that import with `from`, and each node type an import's own node code defines is led by the
/// import's folder, `imports/<folder>/<module>:<qualname>`, so it is imported from there. Refused, naming each stream, when a stream holds itself, directly
/// or through another stream, and when a held stream does not read. A node, at any level, that
/// is typed `<project name>:<view folder>` or `<project uuid>:<view folder>` for a view the
/// project or one of its imports brings takes that view's type. A link onto a stream fragment
/// naming its port by the UUID of a `GraphInput` or `GraphOutput` node of the stream it places
/// names the port that node declares, and is refused, naming the fragment, when that stream
/// holds no such node.
pub fn graph_document_as_its_project_reads_it(
    project_directory: &Path,
    graph_document: &Value,
    stream_documents_an_edit_staged: &StreamDocumentsAnEditStaged,
) -> Result<Value, String> {
    let mut read = graph_document_with_each_stream_fragment_reference_resolved(
        project_directory,
        graph_document,
        stream_documents_an_edit_staged,
    )?;
    if let Some(node_values) = read.get_mut("nodes").and_then(Value::as_array_mut) {
        each_view_placed_by_its_folder_placed_by_its_type(project_directory, node_values);
    }
    Ok(read)
}

/// Retype each node of `node_values`, at every level, typed `<project name>:<view folder>` or
/// `<project uuid>:<view folder>` for a view the project at `project_directory` or one of its
/// imports brings to that view's type, its own UUID when it names one;
/// nothing changes when no node is so typed or the projects are not read, which the load
/// refuses on its own.
pub(crate) fn each_view_placed_by_its_folder_placed_by_its_type(
    project_directory: &Path,
    node_values: &mut [Value],
) {
    let mut parts_before_the_colon = HashSet::new();
    each_part_before_the_colon_of_a_node_type_at_every_level(
        node_values,
        &mut parts_before_the_colon,
    );
    if parts_before_the_colon.is_empty() {
        return;
    }
    match the_type_of_each_view_placed_by_its_folder(project_directory, &parts_before_the_colon) {
        Ok(retyped) if !retyped.is_empty() => {
            retype_each_node_at_every_level(node_values, &retyped);
        }
        Ok(_) => {}
        Err(not_read) => tracing::debug!(
            project_directory = %project_directory.display(),
            %not_read,
            "no view placed by its project's name is retyped: the project is not read"
        ),
    }
}

/// Add to `parts` the part before the `:` of each node type of `node_values`, and of each
/// fragment one of them places.
fn each_part_before_the_colon_of_a_node_type_at_every_level(
    node_values: &[Value],
    parts: &mut HashSet<String>,
) {
    for node in node_values {
        if let Some((before_the_colon, _)) = node
            .get("type")
            .and_then(Value::as_str)
            .and_then(|node_type| node_type.split_once(':'))
        {
            parts.insert(before_the_colon.to_owned());
        }
        if let Some(fragment_nodes) = node
            .get("fragment")
            .and_then(|fragment| fragment.get("nodes"))
            .and_then(Value::as_array)
        {
            each_part_before_the_colon_of_a_node_type_at_every_level(fragment_nodes, parts);
        }
    }
}

fn graph_document_with_each_stream_fragment_reference_resolved(
    project_directory: &Path,
    graph_document: &Value,
    staged: &StreamDocumentsAnEditStaged,
) -> Result<Value, String> {
    if !graph_document_holds_a_stream_fragment(graph_document) {
        return Ok(graph_document.clone());
    }
    let project = TatolabProjectFile::read_from_project_directory(project_directory)
        .map_err(|refusal| refusal.to_string())?
        .project;
    let mut resolved = stream_document_in_the_current_shape(graph_document.clone());
    let stream_asset = resolved
        .get("asset")
        .and_then(Value::as_str)
        .and_then(|asset| Uuid::parse_str(asset).ok());
    let mut streams_being_resolved = Vec::new();
    if let Some(stream_asset) = stream_asset {
        streams_being_resolved.push(HeldStreamBeingResolved {
            project,
            stream_asset,
            named_as: format!("stream {stream_asset}"),
        });
    }
    let context = ProjectHoldingTheReferences {
        project_directory: project_directory.to_path_buf(),
        project,
        root_project: project,
        root_project_directory: project_directory.to_path_buf(),
        staged,
    };
    let placements = HowTheLevelsPlacementsNameWhatTheyPlace::of_the_document(&resolved);
    if let Value::Object(level) = &mut resolved {
        resolve_each_stream_fragment_of_the_level(
            &context,
            level,
            placements,
            &mut streams_being_resolved,
        )?;
    }
    Ok(resolved)
}

/// The fragment the stream fragment node `fragment_node` places for `held_stream`, its config's
/// `stream`, in a stream of the project at `project_directory`.
pub fn the_fragment_a_stream_fragment_places(
    project_directory: &Path,
    fragment_node: Uuid,
    held_stream: &Value,
) -> Result<Value, String> {
    let project = TatolabProjectFile::read_from_project_directory(project_directory)
        .map_err(|refusal| refusal.to_string())?
        .project;
    let context = ProjectHoldingTheReferences {
        project_directory: project_directory.to_path_buf(),
        project,
        root_project: project,
        root_project_directory: project_directory.to_path_buf(),
        staged: &StreamDocumentsAnEditStaged::default(),
    };
    the_fragment_held_stream_places(
        &context,
        fragment_node,
        held_stream,
        HowTheLevelsPlacementsNameWhatTheyPlace::EachUnderItsPlacement,
        &mut Vec::new(),
    )
}

/// The graph document and file name of the stream `stream_asset` of the import `from`, as the
/// project at `project_directory` resolves it, each link onto a stream it places naming its
/// port as that stream declares it.
pub fn the_stream_document_of_an_import(
    project_directory: &Path,
    from: Uuid,
    stream_asset: Uuid,
) -> Result<(Value, String), String> {
    let import_folder =
        the_folder_of_an_import(project_directory, from).map_err(|refusal| refusal.to_string())?;
    let (mut document, stream_name) = read_the_held_stream(&import_folder, from, stream_asset)?;
    each_link_onto_a_placed_stream_named_by_its_port(&mut document, &[], &mut |held_stream| {
        let placed_stream = Uuid::parse_str(held_stream.get("asset")?.as_str()?).ok()?;
        let (placed_document, _) = match held_stream.get("from") {
            None => read_the_held_stream(&import_folder, from, placed_stream),
            Some(placed_from) => the_stream_document_of_an_import_as_its_file_holds_it(
                project_directory,
                Uuid::parse_str(placed_from.as_str()?).ok()?,
                placed_stream,
            ),
        }
        .ok()?;
        let nodes = placed_document.get("nodes")?.as_array()?;
        Some(PortsAPlacedStreamDeclares::of(
            nodes.iter().filter_map(Value::as_object),
        ))
    });
    Ok((document, stream_name))
}

/// The graph document and file name of the stream `stream_asset` of the import `from`, as its
/// file holds it.
pub(crate) fn the_stream_document_of_an_import_as_its_file_holds_it(
    project_directory: &Path,
    from: Uuid,
    stream_asset: Uuid,
) -> Result<(Value, String), String> {
    let import_folder =
        the_folder_of_an_import(project_directory, from).map_err(|refusal| refusal.to_string())?;
    read_the_held_stream(&import_folder, from, stream_asset)
}

/// Whether `level`, a graph document or a fragment, holds a stream fragment at any depth.
pub fn graph_document_holds_a_stream_fragment(level: &Value) -> bool {
    level
        .get("nodes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|node| {
            node.get("type").and_then(Value::as_str) == Some(STREAM_FRAGMENT_NODE_TYPE)
                || node
                    .get("fragment")
                    .is_some_and(graph_document_holds_a_stream_fragment)
        })
}

/// The graph document of each stream an edit has staged and not yet written, by the project
/// holding it and its stream asset, beside the stream's name: a stream fragment placing one of
/// them places it as staged, not as its document is on disk.
#[derive(Clone, Debug, Default)]
pub struct StreamDocumentsAnEditStaged {
    each_by_project_and_stream_asset: BTreeMap<(Uuid, Uuid), StreamDocumentAnEditStaged>,
}

#[derive(Clone, Debug)]
struct StreamDocumentAnEditStaged {
    document: Value,
    stream_name: String,
}

impl StreamDocumentsAnEditStaged {
    /// Hold `document`, the graph document of the stream `stream_name`, the stream asset
    /// `stream_asset` of the project `project`, as the edit staged it.
    pub fn stage(
        &mut self,
        project: Uuid,
        stream_asset: Uuid,
        stream_name: String,
        document: Value,
    ) {
        self.each_by_project_and_stream_asset.insert(
            (project, stream_asset),
            StreamDocumentAnEditStaged {
                document: stream_document_in_the_current_shape(document),
                stream_name,
            },
        );
    }

    /// Whether the edit staged the stream asset `stream_asset` of the project `project`.
    pub fn holds(&self, project: Uuid, stream_asset: Uuid) -> bool {
        self.each_by_project_and_stream_asset
            .contains_key(&(project, stream_asset))
    }

    /// The graph document and name of the stream asset `stream_asset` of the project `project`,
    /// when the edit staged it.
    fn the_stream_staged(&self, project: Uuid, stream_asset: Uuid) -> Option<(Value, String)> {
        self.each_by_project_and_stream_asset
            .get(&(project, stream_asset))
            .map(|staged| (staged.document.clone(), staged.stream_name.clone()))
    }
}

/// The project and stream asset of each stream `live_graph`, the live graph of a loaded stream
/// of the project `project`, places at any depth, each fragment it places holding the streams
/// that one places: a stream fragment naming `from` places a stream of that import.
pub fn the_streams_a_live_graph_places(
    live_graph: &Value,
    project: Uuid,
) -> BTreeSet<(Uuid, Uuid)> {
    let mut placed = BTreeSet::new();
    each_stream_the_live_level_places(live_graph, project, &mut placed);
    placed
}

fn each_stream_the_live_level_places(
    level: &Value,
    project: Uuid,
    placed: &mut BTreeSet<(Uuid, Uuid)>,
) {
    for node in level
        .get("nodes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if node.get("type").and_then(Value::as_str) == Some(STREAM_FRAGMENT_NODE_TYPE) {
            let held_stream = &node[NODE_INPUT_VALUES_KEY][STREAM_FRAGMENT_HELD_STREAM_CONFIG_KEY];
            let held_project = match held_stream.get("from").and_then(Value::as_str) {
                Some(from) => Uuid::parse_str(from).ok(),
                None => Some(project),
            };
            if let (Some(held_project), Some(stream_asset)) = (
                held_project,
                held_stream
                    .get("asset")
                    .and_then(Value::as_str)
                    .and_then(|asset| Uuid::parse_str(asset).ok()),
            ) {
                placed.insert((held_project, stream_asset));
            }
        }
        if let Some(fragment) = node.get("fragment") {
            each_stream_the_live_level_places(fragment, project, placed);
        }
    }
}

struct ProjectHoldingTheReferences<'staged> {
    project_directory: PathBuf,
    project: Uuid,
    root_project: Uuid,
    root_project_directory: PathBuf,
    staged: &'staged StreamDocumentsAnEditStaged,
}

struct HeldStreamBeingResolved {
    project: Uuid,
    stream_asset: Uuid,
    named_as: String,
}

/// How the stream fragments of a level name the nodes and groups of the streams they place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HowTheLevelsPlacementsNameWhatTheyPlace {
    /// Each under the UUID its placement gives it, so a stream placed twice shares no UUID.
    EachUnderItsPlacement,
    /// Each under its own UUID: the level is an open project's root, which places each of its
    /// comps once, and the project holds no node UUID twice.
    EachUnderItsOwnUuid,
}

impl HowTheLevelsPlacementsNameWhatTheyPlace {
    /// How the own level of `document` names what it places: under its own UUIDs for an open
    /// project's root.
    fn of_the_document(document: &Value) -> Self {
        if document.get(PROJECT_ROOT_GRAPH_DOCUMENT_KEY) == Some(&Value::Bool(true)) {
            Self::EachUnderItsOwnUuid
        } else {
            Self::EachUnderItsPlacement
        }
    }
}

fn resolve_each_stream_fragment_of_the_level(
    context: &ProjectHoldingTheReferences<'_>,
    level: &mut Map<String, Value>,
    placements: HowTheLevelsPlacementsNameWhatTheyPlace,
    streams_being_resolved: &mut Vec<HeldStreamBeingResolved>,
) -> Result<(), String> {
    let Some(Value::Array(nodes)) = level.get_mut("nodes") else {
        return Ok(());
    };
    for node in nodes.iter_mut().filter_map(Value::as_object_mut) {
        if node.get("type").and_then(Value::as_str) == Some(STREAM_FRAGMENT_NODE_TYPE) {
            let fragment_node = node
                .get("id")
                .and_then(Value::as_str)
                .and_then(|id| Uuid::parse_str(id).ok())
                .ok_or("a stream fragment holds no UUID as its `id`")?;
            let fragment = match node
                .get(NODE_INPUT_VALUES_KEY)
                .and_then(|input_values| input_values.get(STREAM_FRAGMENT_HELD_STREAM_CONFIG_KEY))
            {
                // A stream fragment added with no stream yet places nothing until one is set.
                None | Some(Value::Null) => json!({ "nodes": [], "links": [] }),
                Some(held_stream) => the_fragment_held_stream_places(
                    context,
                    fragment_node,
                    held_stream,
                    placements,
                    streams_being_resolved,
                )?,
            };
            node.insert("fragment".to_owned(), fragment);
        } else if let Some(Value::Object(fragment)) = node.get_mut("fragment") {
            resolve_each_stream_fragment_of_the_level(
                context,
                fragment,
                HowTheLevelsPlacementsNameWhatTheyPlace::EachUnderItsPlacement,
                streams_being_resolved,
            )?;
        }
    }
    each_link_onto_a_placed_stream_named_by_the_port_its_fragment_declares(level)
}

/// Each link of `level` onto a stream fragment that names its port by the UUID of an interface
/// node of the stream it places, named by the port that node declares in the fragment it
/// places; refused when that stream holds no such interface node.
fn each_link_onto_a_placed_stream_named_by_the_port_its_fragment_declares(
    level: &mut Map<String, Value>,
) -> Result<(), String> {
    with_the_nodes_and_links_of_the_level(level, |nodes, links| {
        each_end_on_a_placing_node_renamed(
            nodes,
            links,
            &mut |placing_node| {
                let fragment_nodes = placing_node.get("fragment")?.get("nodes")?.as_array()?;
                Some(PortsAPlacedStreamDeclares::of(
                    fragment_nodes.iter().filter_map(Value::as_object),
                ))
            },
            &mut |ports, placing_node, direction, port| {
                let (Ok(interface_node), Some(fragment_node)) =
                    (Uuid::parse_str(port), node_uuid_of(placing_node))
                else {
                    return Ok(None);
                };
                ports
                    .port_of(direction, uuid_placed_under(fragment_node, interface_node))
                    .map(|port| Some(port.to_owned()))
                    .ok_or_else(|| {
                        the_refusal_of_an_interface_node_the_placed_stream_does_not_hold(
                            placing_node,
                            direction,
                            interface_node,
                        )
                    })
            },
        )
    })
    .unwrap_or(Ok(()))
}

fn the_fragment_held_stream_places(
    context: &ProjectHoldingTheReferences<'_>,
    fragment_node: Uuid,
    held_stream: &Value,
    placements: HowTheLevelsPlacementsNameWhatTheyPlace,
    streams_being_resolved: &mut Vec<HeldStreamBeingResolved>,
) -> Result<Value, String> {
    let stream_asset = held_stream
        .get("asset")
        .and_then(Value::as_str)
        .and_then(|asset| Uuid::parse_str(asset).ok())
        .ok_or_else(|| {
            format!(
                "stream fragment {fragment_node} names no stream: its input value \
                 `{STREAM_FRAGMENT_HELD_STREAM_CONFIG_KEY}` holds no `asset` UUID"
            )
        })?;
    let from = match held_stream.get("from") {
        None => None,
        Some(from) => Some(
            from.as_str()
                .and_then(|from| Uuid::parse_str(from).ok())
                .ok_or_else(|| {
                    format!("stream fragment {fragment_node}'s `from` is no project's UUID")
                })?,
        ),
    };
    let held_context = match from {
        None => ProjectHoldingTheReferences {
            project_directory: context.project_directory.clone(),
            project: context.project,
            root_project: context.root_project,
            root_project_directory: context.root_project_directory.clone(),
            staged: context.staged,
        },
        Some(from) => ProjectHoldingTheReferences {
            project_directory: the_folder_of_an_import(&context.project_directory, from)
                .map_err(|refusal| format!("stream fragment {fragment_node}: {refusal}"))?,
            project: from,
            root_project: context.root_project,
            root_project_directory: context.root_project_directory.clone(),
            staged: context.staged,
        },
    };
    let (held_document, stream_name) = match context
        .staged
        .the_stream_staged(held_context.project, stream_asset)
    {
        Some(staged) => staged,
        None => read_the_held_stream(
            &held_context.project_directory,
            held_context.project,
            stream_asset,
        )?,
    };
    let named_as = format!("`{stream_name}` ({stream_asset})");
    if streams_being_resolved
        .iter()
        .any(|held| held.project == held_context.project && held.stream_asset == stream_asset)
    {
        let cycle: Vec<&str> = streams_being_resolved
            .iter()
            .map(|held| held.named_as.as_str())
            .chain(std::iter::once(named_as.as_str()))
            .collect();
        return Err(format!(
            "the streams {} hold one another as fragments in a cycle, so none of them loads",
            cycle.join(" -> ")
        ));
    }
    streams_being_resolved.push(HeldStreamBeingResolved {
        project: held_context.project,
        stream_asset,
        named_as,
    });
    let mut fragment = Map::new();
    if let Value::Object(held_level) = &held_document {
        for key in KEYS_OF_A_HELD_STREAM_A_FRAGMENT_PLACES {
            if let Some(value) = held_level.get(key) {
                fragment.insert(key.to_owned(), value.clone());
            }
        }
    }
    resolve_each_stream_fragment_of_the_level(
        &held_context,
        &mut fragment,
        HowTheLevelsPlacementsNameWhatTheyPlace::EachUnderItsPlacement,
        streams_being_resolved,
    )?;
    streams_being_resolved.pop();
    if let Some(import_folder) = held_context.import_folder_relative_to_the_root_project() {
        each_node_type_the_imports_own_code_defines_led_by_its_folder(
            &mut fragment,
            &held_context.project_directory,
            &import_folder,
        )?;
    }
    if placements == HowTheLevelsPlacementsNameWhatTheyPlace::EachUnderItsPlacement {
        each_node_and_group_given_its_uuid_under(&mut fragment, fragment_node);
    }
    let mut fragment = Value::Object(fragment);
    if held_context.project != held_context.root_project {
        asset_references_made_references_into_the_import(&mut fragment, held_context.project);
    }
    Ok(fragment)
}

impl ProjectHoldingTheReferences<'_> {
    /// The folder of the import holding the references, relative to the root project, as a
    /// node type names it; `None` for the root project itself.
    fn import_folder_relative_to_the_root_project(&self) -> Option<String> {
        let relative = self
            .project_directory
            .strip_prefix(&self.root_project_directory)
            .ok()?;
        let components: Vec<String> = relative
            .components()
            .map(|component| component.as_os_str().to_string_lossy().into_owned())
            .collect();
        (!components.is_empty())
            .then(|| components.join(&IMPORT_FOLDER_OF_A_NODE_TYPE_SEPARATOR.to_string()))
    }
}

/// Lead each node type of `level`, at every level of a graph generator's stored output it holds,
/// with `import_folder` where the import at `import_directory` holds its module's top-level
/// package or file. A stream fragment's own nodes are left alone: they were named when it was
/// placed, from the project holding its stream.
fn each_node_type_the_imports_own_code_defines_led_by_its_folder(
    level: &mut Map<String, Value>,
    import_directory: &Path,
    import_folder: &str,
) -> Result<(), String> {
    let Some(Value::Array(nodes)) = level.get_mut("nodes") else {
        return Ok(());
    };
    for node in nodes.iter_mut().filter_map(Value::as_object_mut) {
        if node.get("type").and_then(Value::as_str) == Some(STREAM_FRAGMENT_NODE_TYPE) {
            continue;
        }
        if let Some(Value::Object(stored_output)) = node.get_mut("fragment") {
            each_node_type_the_imports_own_code_defines_led_by_its_folder(
                stored_output,
                import_directory,
                import_folder,
            )?;
            continue;
        }
        let Some(Value::String(node_type)) = node.get_mut("type") else {
            continue;
        };
        if the_imports_own_code_defines(import_directory, node_type) {
            *node_type =
                NodeClassImportPath::of_a_class_in_an_import_folder(import_folder, node_type)
                    .map_err(|refusal| refusal.to_string())?
                    .as_str()
                    .to_owned();
        }
    }
    Ok(())
}

/// Whether `node_type`, a Python `<module>:<qualname>`, names a module whose top-level package
/// or file the import at `import_directory` holds.
fn the_imports_own_code_defines(import_directory: &Path, node_type: &str) -> bool {
    let Some((module_name, qualname)) = node_type.split_once(':') else {
        return false;
    };
    if module_name.is_empty()
        || qualname.is_empty()
        || node_type.contains("::")
        || node_type.contains(IMPORT_FOLDER_OF_A_NODE_TYPE_SEPARATOR)
        || NodeClassImportPath::new(node_type).map_or(true, |path| path.names_a_built_in_node())
    {
        return false;
    }
    let top_level_module = module_name.split('.').next().unwrap_or(module_name);
    import_directory.join(top_level_module).is_dir()
        || import_directory
            .join(format!("{top_level_module}.py"))
            .is_file()
}

fn read_the_held_stream(
    project_directory: &Path,
    project: Uuid,
    stream_asset: Uuid,
) -> Result<(Value, String), String> {
    let stream_document = project_stream_documents(project_directory)
        .map_err(|refusal| refusal.to_string())?
        .into_iter()
        .find(|stream_document| stream_document.stream_asset(project) == stream_asset)
        .ok_or_else(|| {
            format!(
                "{} holds no stream {stream_asset}",
                project_directory.display()
            )
        })?;
    let bytes = stream_document
        .bytes
        .as_ref()
        .map_err(|not_read| format!("`{}` does not read: {not_read}", stream_document.path))?;
    let document = serde_json::from_slice(bytes)
        .map_err(|not_parsed| format!("`{}` does not parse: {not_parsed}", stream_document.path))?;
    Ok((
        stream_document_in_the_current_shape(document),
        stream_document.stream_name().to_owned(),
    ))
}

/// Give each node and group of `level`, at every level of a fragment it holds, the UUID
/// UUIDv5(`namespace`, its own), and each link end and group membership the node's.
fn each_node_and_group_given_its_uuid_under(level: &mut Map<String, Value>, namespace: Uuid) {
    let placed_uuid_of = |held: &str| -> Option<String> {
        Uuid::parse_str(held)
            .ok()
            .map(|held| uuid_placed_under(namespace, held).to_string())
    };
    let mut placed_uuid_of_each_node: BTreeMap<String, String> = BTreeMap::new();
    if let Some(Value::Array(nodes)) = level.get_mut("nodes") {
        for node in nodes.iter_mut().filter_map(Value::as_object_mut) {
            if let Some(Value::String(id)) = node.get_mut("id")
                && let Some(placed) = placed_uuid_of(id)
            {
                placed_uuid_of_each_node.insert(id.clone(), placed.clone());
                *id = placed;
            }
            if let Some(Value::Object(studio)) = node.get_mut("studio")
                && let Some(Value::String(group)) = studio.get_mut("group")
                && let Some(placed) = placed_uuid_of(group)
            {
                *group = placed;
            }
            if let Some(Value::Object(fragment)) = node.get_mut("fragment") {
                each_node_and_group_given_its_uuid_under(fragment, namespace);
            }
        }
    }
    if let Some(Value::Array(links)) = level.get_mut("links") {
        for link in links.iter_mut().filter_map(Value::as_object_mut) {
            for end_key in ["source", "target"] {
                if let Some(Value::Object(end)) = link.get_mut(end_key)
                    && let Some(Value::String(node)) = end.get_mut("node")
                    && let Some(placed) = placed_uuid_of_each_node.get(node.as_str())
                {
                    *node = placed.clone();
                }
            }
        }
    }
    if let Some(Value::Array(groups)) = level.get_mut("groups") {
        for group in groups.iter_mut().filter_map(Value::as_object_mut) {
            if let Some(Value::String(id)) = group.get_mut("id")
                && let Some(placed) = placed_uuid_of(id)
            {
                *id = placed;
            }
        }
    }
}
