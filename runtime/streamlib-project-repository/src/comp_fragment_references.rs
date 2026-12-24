// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};
use streamlib_node_schema::{IMPORT_FOLDER_OF_A_NODE_TYPE_SEPARATOR, NodeClassImportPath};
use uuid::Uuid;

use crate::comp_document_upgrade::{NODE_INPUT_VALUES_KEY, comp_document_in_the_current_shape};
use crate::comp_graph_document::{
    COMP_NODE_HELD_COMP_CONFIG_KEY, COMP_NODE_TYPE,
    asset_references_made_references_into_the_import, node_uuid_of, uuid_placed_under,
};
use crate::comp_graph_placed_comp_ports::{
    PortsAPlacedCompDeclares, each_end_on_a_placing_node_renamed,
    each_link_onto_a_placed_comp_named_by_its_port,
    the_refusal_of_an_interface_node_the_placed_comp_does_not_hold,
    with_the_nodes_and_links_of_the_level,
};
use crate::project_comp_document::PROJECT_ROOT_GRAPH_DOCUMENT_KEY;
use crate::project_comp_document::{ProjectCompDocument, project_comp_documents};
use crate::project_file::TatolabProjectFile;
use crate::project_import_folders::the_folder_of_an_import;
use crate::project_views::{
    retype_each_node_at_every_level, the_type_of_each_view_placed_by_its_folder,
};

/// The keys of a held comp's graph document a comp fragment places: its graph.
const KEYS_OF_A_HELD_COMP_A_FRAGMENT_PLACES: [&str; 4] = ["nodes", "links", "groups", "studio"];

/// The comp asset of each of `comp_documents` that another of them places, at any level, by
/// a comp fragment naming no `from`: a comp of the same project, which runs only inside the
/// comps placing it. A document that does not read places nothing.
pub fn comp_assets_another_comp_of_the_project_places(
    comp_documents: &[ProjectCompDocument],
) -> BTreeSet<Uuid> {
    let mut placed_comp_assets = BTreeSet::new();
    for comp_document in comp_documents {
        let Some(document) = comp_document
            .bytes
            .as_ref()
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok())
            .map(comp_document_in_the_current_shape)
        else {
            continue;
        };
        let placing_comp_asset = comp_document.asset_written_in_it().ok();
        let mut placed_by_this_comp = BTreeSet::new();
        each_comp_of_the_project_the_level_places(&document, &mut placed_by_this_comp);
        placed_comp_assets.extend(
            placed_by_this_comp
                .into_iter()
                .filter(|placed| Some(*placed) != placing_comp_asset),
        );
    }
    placed_comp_assets
}

/// The comp asset of each comp of the same project `graph_document` places, at any level,
/// by a comp fragment naming no `from`.
pub fn comp_assets_of_the_project_a_graph_document_places(
    graph_document: &Value,
) -> BTreeSet<Uuid> {
    let mut placed = BTreeSet::new();
    each_comp_of_the_project_the_level_places(graph_document, &mut placed);
    placed
}

fn each_comp_of_the_project_the_level_places(level: &Value, placed: &mut BTreeSet<Uuid>) {
    for node in level
        .get("nodes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if node.get("type").and_then(Value::as_str) == Some(COMP_NODE_TYPE) {
            let held_comp = &node[NODE_INPUT_VALUES_KEY][COMP_NODE_HELD_COMP_CONFIG_KEY];
            if held_comp.get("from").is_none()
                && let Some(comp_asset) = held_comp
                    .get("asset")
                    .and_then(Value::as_str)
                    .and_then(|asset| Uuid::parse_str(asset).ok())
            {
                placed.insert(comp_asset);
            }
        } else if let Some(fragment) = node.get("fragment") {
            each_comp_of_the_project_the_level_places(fragment, placed);
        }
    }
}

/// `graph_document`, a comp of the project at `project_directory`, with each comp fragment
/// it holds, `{"comp": {"asset", "from"?}}`, given the graph of the comp it names as its
/// `fragment`: read from this project, or from the import `from` names, as its document is on
/// disk now, or as an edit staged it when `comp_documents_an_edit_staged` holds it, and
/// resolved in turn. Each node and group the fragment places takes the UUID
/// UUIDv5(fragment node's UUID, its own UUID), each asset reference into an import names
/// that import with `from`, and each node type an import's own node code defines is led by the
/// import's folder, `imports/<folder>/<module>:<qualname>`, so it is imported from there. Refused, naming each project, when a project holds itself, directly
/// or through another project, and when a held project does not read. A node, at any level, that
/// is typed `<project name>:<view folder>` or `<project uuid>:<view folder>` for a view the
/// project or one of its imports brings takes that view's type. A link onto a comp fragment
/// naming its port by the UUID of a `GraphInput` or `GraphOutput` node of the comp it places
/// names the port that node declares, and is refused, naming the fragment, when that comp
/// holds no such node.
pub fn graph_document_as_its_project_reads_it(
    project_directory: &Path,
    graph_document: &Value,
    comp_documents_an_edit_staged: &CompDocumentsAnEditStaged,
) -> Result<Value, String> {
    let mut read = graph_document_with_each_comp_fragment_reference_resolved(
        project_directory,
        graph_document,
        comp_documents_an_edit_staged,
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

fn graph_document_with_each_comp_fragment_reference_resolved(
    project_directory: &Path,
    graph_document: &Value,
    staged: &CompDocumentsAnEditStaged,
) -> Result<Value, String> {
    if !graph_document_holds_a_comp_fragment(graph_document) {
        return Ok(graph_document.clone());
    }
    let project = TatolabProjectFile::read_from_project_directory(project_directory)
        .map_err(|refusal| refusal.to_string())?
        .project;
    let mut resolved = comp_document_in_the_current_shape(graph_document.clone());
    let comp_asset = resolved
        .get("asset")
        .and_then(Value::as_str)
        .and_then(|asset| Uuid::parse_str(asset).ok());
    let mut projects_being_resolved = Vec::new();
    if let Some(comp_asset) = comp_asset {
        projects_being_resolved.push(HeldCompBeingResolved {
            project,
            comp_asset,
            named_as: format!("comp {comp_asset}"),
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
        resolve_each_comp_fragment_of_the_level(
            &context,
            level,
            placements,
            &mut projects_being_resolved,
        )?;
    }
    Ok(resolved)
}

/// The fragment the comp fragment node `fragment_node` places for `held_comp`, its config's
/// `comp`, in a comp of the project at `project_directory`.
pub fn the_fragment_a_comp_fragment_places(
    project_directory: &Path,
    fragment_node: Uuid,
    held_comp: &Value,
) -> Result<Value, String> {
    let project = TatolabProjectFile::read_from_project_directory(project_directory)
        .map_err(|refusal| refusal.to_string())?
        .project;
    let context = ProjectHoldingTheReferences {
        project_directory: project_directory.to_path_buf(),
        project,
        root_project: project,
        root_project_directory: project_directory.to_path_buf(),
        staged: &CompDocumentsAnEditStaged::default(),
    };
    the_fragment_held_comp_places(
        &context,
        fragment_node,
        held_comp,
        HowTheLevelsPlacementsNameWhatTheyPlace::EachUnderItsPlacement,
        &mut Vec::new(),
    )
}

/// The graph document and file name of the comp `comp_asset` of the import `from`, as the
/// project at `project_directory` resolves it, each link onto a comp it places naming its
/// port as that project declares it.
pub fn the_comp_document_of_an_import(
    project_directory: &Path,
    from: Uuid,
    comp_asset: Uuid,
) -> Result<(Value, String), String> {
    let import_folder =
        the_folder_of_an_import(project_directory, from).map_err(|refusal| refusal.to_string())?;
    let (mut document, comp_name) = read_the_held_comp(&import_folder, from, comp_asset)?;
    each_link_onto_a_placed_comp_named_by_its_port(&mut document, &[], &mut |held_comp| {
        let placed_comp = Uuid::parse_str(held_comp.get("asset")?.as_str()?).ok()?;
        let (placed_document, _) = match held_comp.get("from") {
            None => read_the_held_comp(&import_folder, from, placed_comp),
            Some(placed_from) => the_comp_document_of_an_import_as_its_file_holds_it(
                project_directory,
                Uuid::parse_str(placed_from.as_str()?).ok()?,
                placed_comp,
            ),
        }
        .ok()?;
        let nodes = placed_document.get("nodes")?.as_array()?;
        Some(PortsAPlacedCompDeclares::of(
            nodes.iter().filter_map(Value::as_object),
        ))
    });
    Ok((document, comp_name))
}

/// The graph document and file name of the comp `comp_asset` of the import `from`, as its
/// file holds it.
pub(crate) fn the_comp_document_of_an_import_as_its_file_holds_it(
    project_directory: &Path,
    from: Uuid,
    comp_asset: Uuid,
) -> Result<(Value, String), String> {
    let import_folder =
        the_folder_of_an_import(project_directory, from).map_err(|refusal| refusal.to_string())?;
    read_the_held_comp(&import_folder, from, comp_asset)
}

/// Whether `level`, a graph document or a fragment, holds a comp fragment at any depth.
pub fn graph_document_holds_a_comp_fragment(level: &Value) -> bool {
    level
        .get("nodes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|node| {
            node.get("type").and_then(Value::as_str) == Some(COMP_NODE_TYPE)
                || node
                    .get("fragment")
                    .is_some_and(graph_document_holds_a_comp_fragment)
        })
}

/// The graph document of each comp an edit has staged and not yet written, by the project
/// holding it and its comp asset, beside the comp's name: a comp fragment placing one of
/// them places it as staged, not as its document is on disk.
#[derive(Clone, Debug, Default)]
pub struct CompDocumentsAnEditStaged {
    each_by_project_and_comp_asset: BTreeMap<(Uuid, Uuid), CompDocumentAnEditStaged>,
}

#[derive(Clone, Debug)]
struct CompDocumentAnEditStaged {
    document: Value,
    comp_name: String,
}

impl CompDocumentsAnEditStaged {
    /// Hold `document`, the graph document of the comp `comp_name`, the comp asset
    /// `comp_asset` of the project `project`, as the edit staged it.
    pub fn stage(&mut self, project: Uuid, comp_asset: Uuid, comp_name: String, document: Value) {
        self.each_by_project_and_comp_asset.insert(
            (project, comp_asset),
            CompDocumentAnEditStaged {
                document: comp_document_in_the_current_shape(document),
                comp_name,
            },
        );
    }

    /// Whether the edit staged the comp asset `comp_asset` of the project `project`.
    pub fn holds(&self, project: Uuid, comp_asset: Uuid) -> bool {
        self.each_by_project_and_comp_asset
            .contains_key(&(project, comp_asset))
    }

    /// The graph document and name of the comp asset `comp_asset` of the project `project`,
    /// when the edit staged it.
    fn the_project_staged(&self, project: Uuid, comp_asset: Uuid) -> Option<(Value, String)> {
        self.each_by_project_and_comp_asset
            .get(&(project, comp_asset))
            .map(|staged| (staged.document.clone(), staged.comp_name.clone()))
    }
}

/// The project and comp asset of each comp `live_graph`, the live graph of a loaded comp
/// of the project `project`, places at any depth, each fragment it places holding the comps
/// that one places: a comp fragment naming `from` places a comp of that import.
pub fn the_comps_a_live_graph_places(live_graph: &Value, project: Uuid) -> BTreeSet<(Uuid, Uuid)> {
    let mut placed = BTreeSet::new();
    each_project_the_live_level_places(live_graph, project, &mut placed);
    placed
}

fn each_project_the_live_level_places(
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
        if node.get("type").and_then(Value::as_str) == Some(COMP_NODE_TYPE) {
            let held_comp = &node[NODE_INPUT_VALUES_KEY][COMP_NODE_HELD_COMP_CONFIG_KEY];
            let held_project = match held_comp.get("from").and_then(Value::as_str) {
                Some(from) => Uuid::parse_str(from).ok(),
                None => Some(project),
            };
            if let (Some(held_project), Some(comp_asset)) = (
                held_project,
                held_comp
                    .get("asset")
                    .and_then(Value::as_str)
                    .and_then(|asset| Uuid::parse_str(asset).ok()),
            ) {
                placed.insert((held_project, comp_asset));
            }
        }
        if let Some(fragment) = node.get("fragment") {
            each_project_the_live_level_places(fragment, project, placed);
        }
    }
}

struct ProjectHoldingTheReferences<'staged> {
    project_directory: PathBuf,
    project: Uuid,
    root_project: Uuid,
    root_project_directory: PathBuf,
    staged: &'staged CompDocumentsAnEditStaged,
}

struct HeldCompBeingResolved {
    project: Uuid,
    comp_asset: Uuid,
    named_as: String,
}

/// How the comp fragments of a level name the nodes and groups of the comps they place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HowTheLevelsPlacementsNameWhatTheyPlace {
    /// Each under the UUID its placement gives it, so a comp placed twice shares no UUID.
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

fn resolve_each_comp_fragment_of_the_level(
    context: &ProjectHoldingTheReferences<'_>,
    level: &mut Map<String, Value>,
    placements: HowTheLevelsPlacementsNameWhatTheyPlace,
    projects_being_resolved: &mut Vec<HeldCompBeingResolved>,
) -> Result<(), String> {
    let Some(Value::Array(nodes)) = level.get_mut("nodes") else {
        return Ok(());
    };
    for node in nodes.iter_mut().filter_map(Value::as_object_mut) {
        if node.get("type").and_then(Value::as_str) == Some(COMP_NODE_TYPE) {
            let fragment_node = node
                .get("id")
                .and_then(Value::as_str)
                .and_then(|id| Uuid::parse_str(id).ok())
                .ok_or("a comp fragment holds no UUID as its `id`")?;
            let fragment = match node
                .get(NODE_INPUT_VALUES_KEY)
                .and_then(|input_values| input_values.get(COMP_NODE_HELD_COMP_CONFIG_KEY))
            {
                // A comp fragment added with no comp yet places nothing until one is set.
                None | Some(Value::Null) => json!({ "nodes": [], "links": [] }),
                Some(held_comp) => the_fragment_held_comp_places(
                    context,
                    fragment_node,
                    held_comp,
                    placements,
                    projects_being_resolved,
                )?,
            };
            node.insert("fragment".to_owned(), fragment);
        } else if let Some(Value::Object(fragment)) = node.get_mut("fragment") {
            resolve_each_comp_fragment_of_the_level(
                context,
                fragment,
                HowTheLevelsPlacementsNameWhatTheyPlace::EachUnderItsPlacement,
                projects_being_resolved,
            )?;
        }
    }
    each_link_onto_a_placed_comp_named_by_the_port_its_fragment_declares(level)
}

/// Each link of `level` onto a comp fragment that names its port by the UUID of an interface
/// node of the comp it places, named by the port that node declares in the fragment it
/// places; refused when that comp holds no such interface node.
fn each_link_onto_a_placed_comp_named_by_the_port_its_fragment_declares(
    level: &mut Map<String, Value>,
) -> Result<(), String> {
    with_the_nodes_and_links_of_the_level(level, |nodes, links| {
        each_end_on_a_placing_node_renamed(
            nodes,
            links,
            &mut |placing_node| {
                let fragment_nodes = placing_node.get("fragment")?.get("nodes")?.as_array()?;
                Some(PortsAPlacedCompDeclares::of(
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
                        the_refusal_of_an_interface_node_the_placed_comp_does_not_hold(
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

fn the_fragment_held_comp_places(
    context: &ProjectHoldingTheReferences<'_>,
    fragment_node: Uuid,
    held_comp: &Value,
    placements: HowTheLevelsPlacementsNameWhatTheyPlace,
    projects_being_resolved: &mut Vec<HeldCompBeingResolved>,
) -> Result<Value, String> {
    let comp_asset = held_comp
        .get("asset")
        .and_then(Value::as_str)
        .and_then(|asset| Uuid::parse_str(asset).ok())
        .ok_or_else(|| {
            format!(
                "comp node {fragment_node} names no comp: its input value \
                 `{COMP_NODE_HELD_COMP_CONFIG_KEY}` holds no `asset` UUID"
            )
        })?;
    let from = match held_comp.get("from") {
        None => None,
        Some(from) => Some(
            from.as_str()
                .and_then(|from| Uuid::parse_str(from).ok())
                .ok_or_else(|| {
                    format!("comp fragment {fragment_node}'s `from` is no project's UUID")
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
                .map_err(|refusal| format!("comp fragment {fragment_node}: {refusal}"))?,
            project: from,
            root_project: context.root_project,
            root_project_directory: context.root_project_directory.clone(),
            staged: context.staged,
        },
    };
    let (held_document, comp_name) = match context
        .staged
        .the_project_staged(held_context.project, comp_asset)
    {
        Some(staged) => staged,
        None => read_the_held_comp(
            &held_context.project_directory,
            held_context.project,
            comp_asset,
        )?,
    };
    let named_as = format!("`{comp_name}` ({comp_asset})");
    if let Some(why) =
        crate::project_comp_document::why_a_comp_naming_what_its_project_names_does_not_read(
            &held_document,
        )
    {
        return Err(format!("the comp {named_as} {why}"));
    }
    if projects_being_resolved
        .iter()
        .any(|held| held.project == held_context.project && held.comp_asset == comp_asset)
    {
        let cycle: Vec<&str> = projects_being_resolved
            .iter()
            .map(|held| held.named_as.as_str())
            .chain(std::iter::once(named_as.as_str()))
            .collect();
        return Err(format!(
            "the comps {} hold one another as fragments in a cycle, so none of them loads",
            cycle.join(" -> ")
        ));
    }
    projects_being_resolved.push(HeldCompBeingResolved {
        project: held_context.project,
        comp_asset,
        named_as,
    });
    let mut fragment = Map::new();
    if let Value::Object(held_level) = &held_document {
        for key in KEYS_OF_A_HELD_COMP_A_FRAGMENT_PLACES {
            if let Some(value) = held_level.get(key) {
                fragment.insert(key.to_owned(), value.clone());
            }
        }
    }
    resolve_each_comp_fragment_of_the_level(
        &held_context,
        &mut fragment,
        HowTheLevelsPlacementsNameWhatTheyPlace::EachUnderItsPlacement,
        projects_being_resolved,
    )?;
    projects_being_resolved.pop();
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
/// package or file. A comp fragment's own nodes are left alone: they were named when it was
/// placed, from the project holding its comp.
fn each_node_type_the_imports_own_code_defines_led_by_its_folder(
    level: &mut Map<String, Value>,
    import_directory: &Path,
    import_folder: &str,
) -> Result<(), String> {
    let Some(Value::Array(nodes)) = level.get_mut("nodes") else {
        return Ok(());
    };
    for node in nodes.iter_mut().filter_map(Value::as_object_mut) {
        if node.get("type").and_then(Value::as_str) == Some(COMP_NODE_TYPE) {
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

fn read_the_held_comp(
    project_directory: &Path,
    project: Uuid,
    comp_asset: Uuid,
) -> Result<(Value, String), String> {
    let comp_document = project_comp_documents(project_directory)
        .map_err(|refusal| refusal.to_string())?
        .into_iter()
        .find(|comp_document| comp_document.comp_asset(project) == comp_asset)
        .ok_or_else(|| format!("{} holds no comp {comp_asset}", project_directory.display()))?;
    let bytes = comp_document
        .bytes
        .as_ref()
        .map_err(|not_read| format!("`{}` does not read: {not_read}", comp_document.path))?;
    let document = serde_json::from_slice(bytes)
        .map_err(|not_parsed| format!("`{}` does not parse: {not_parsed}", comp_document.path))?;
    Ok((
        comp_document_in_the_current_shape(document),
        comp_document.comp_name().to_owned(),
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
