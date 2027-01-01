// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::{BTreeMap, BTreeSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

/// The folder a project keeps its imports in, whose modules never name one of the project's own.
const IMPORTS_DIRECTORY: &str = "imports";

/// Every file a load describes a project's node types from — its Python sources, its dependency
/// files and its views' manifests — by its path in the project, so a reload tells which of them
/// changed since a project's load.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::core::runtime) struct ProjectNodeCodeAsRead {
    file_by_path: Arc<BTreeMap<PathBuf, NodeCodeFileAsRead>>,
}

/// One file of a project's node code.
#[derive(Debug, Clone, PartialEq, Eq)]
struct NodeCodeFileAsRead {
    content_hash: u64,
    /// The module of a file of the project's own that declares shader nodes and nothing else,
    /// and that no other file of the project's own names; `None` for any other file.
    module_of_shader_nodes_nothing_else_names: Option<String>,
}

impl ProjectNodeCodeAsRead {
    /// The node code the project at `project_directory` holds on disk now.
    pub(in crate::core::runtime) fn of_the_project_at(project_directory: &Path) -> Self {
        let mut contents_by_path = BTreeMap::new();
        read_every_node_code_file_under(
            project_directory,
            project_directory,
            &mut contents_by_path,
        );
        let file_by_path = contents_by_path
            .iter()
            .map(|(path, contents)| {
                let mut hasher = DefaultHasher::new();
                contents.hash(&mut hasher);
                let file = NodeCodeFileAsRead {
                    content_hash: hasher.finish(),
                    module_of_shader_nodes_nothing_else_names:
                        the_module_of_shader_nodes_nothing_else_names(
                            path,
                            contents,
                            &contents_by_path,
                        ),
                };
                (path.clone(), file)
            })
            .collect();
        Self {
            file_by_path: Arc::new(file_by_path),
        }
    }

    /// The modules whose code changed since `earlier`, when shader nodes are all they declare,
    /// now and then, and nothing else of the project names them: no node interpreter runs their
    /// code, so replacing the nodes of their types brings a loaded project to it. Empty when
    /// nothing changed; `None` when anything else did, which takes a load.
    pub(in crate::core::runtime) fn the_shader_node_modules_alone_changed_since(
        &self,
        earlier: &Self,
    ) -> Option<BTreeSet<String>> {
        if earlier
            .file_by_path
            .keys()
            .any(|path| !self.file_by_path.contains_key(path))
        {
            return None;
        }
        self.file_by_path
            .iter()
            .filter(|(path, file)| {
                earlier
                    .file_by_path
                    .get(*path)
                    .is_none_or(|before| before.content_hash != file.content_hash)
            })
            .map(|(path, file)| {
                let was_of_shader_nodes = earlier.file_by_path.get(path).is_none_or(|before| {
                    before.module_of_shader_nodes_nothing_else_names.is_some()
                });
                file.module_of_shader_nodes_nothing_else_names
                    .clone()
                    .filter(|_| was_of_shader_nodes)
            })
            .collect()
    }
}

/// The module `contents`, the file at `path` of the project, is, when shader nodes are all it
/// declares and none of `contents_by_path` outside the project's imports holds its name but
/// itself. Read as text: a file it reads wrongly is taken for one that declares more, as any
/// name found anywhere is taken for a use of the module, and either way the project is loaded.
fn the_module_of_shader_nodes_nothing_else_names(
    path: &Path,
    contents: &[u8],
    contents_by_path: &BTreeMap<PathBuf, Vec<u8>>,
) -> Option<String> {
    let file_stem = path.file_stem()?.to_str()?;
    if path.extension()? != "py" || file_stem == "__init__" || is_in_an_import(path) {
        return None;
    }
    if !declares_shader_nodes_and_nothing_else(std::str::from_utf8(contents).ok()?) {
        return None;
    }
    let is_named_elsewhere = contents_by_path.iter().any(|(other_path, other_contents)| {
        other_path != path
            && !is_in_an_import(other_path)
            && other_path
                .extension()
                .is_some_and(|extension| extension == "py")
            && names_the_identifier(&String::from_utf8_lossy(other_contents), file_stem)
    });
    if is_named_elsewhere {
        return None;
    }
    let module_segments = path
        .with_extension("")
        .components()
        .map(|component| match component {
            Component::Normal(segment) => segment.to_str().map(str::to_owned),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    Some(module_segments.join("."))
}

fn is_in_an_import(path: &Path) -> bool {
    path.starts_with(IMPORTS_DIRECTORY)
}

/// Whether the Python source `source` decorates something at its top level with `@node.shader`,
/// with nothing but `@node.meta` beside it, and declares no class.
fn declares_shader_nodes_and_nothing_else(source: &str) -> bool {
    let mut declares_a_shader_node = false;
    for line in source.lines() {
        if line.starts_with("@node.shader") {
            declares_a_shader_node = true;
        } else if (line.starts_with('@') && !line.starts_with("@node.meta"))
            || line.starts_with("class ")
        {
            return false;
        }
    }
    declares_a_shader_node
}

/// Whether `source` holds `identifier` as a whole word.
fn names_the_identifier(source: &str, identifier: &str) -> bool {
    let is_of_a_word = |character: char| character.is_alphanumeric() || character == '_';
    source.match_indices(identifier).any(|(start, _)| {
        !source[..start].ends_with(is_of_a_word)
            && !source[start + identifier.len()..].starts_with(is_of_a_word)
    })
}

fn is_a_node_code_file(file_name: &str) -> bool {
    file_name.ends_with(".py")
        || file_name == "pyproject.toml"
        || file_name == "uv.lock"
        || file_name == "tatolab_view.json"
}

fn is_a_directory_holding_no_node_code(directory: &Path, directory_name: &str) -> bool {
    directory_name.starts_with('.')
        || directory_name == "__pycache__"
        || directory_name == "node_modules"
        || directory.join("pyvenv.cfg").exists()
}

fn read_every_node_code_file_under(
    project_directory: &Path,
    directory: &Path,
    node_code_files_by_path: &mut BTreeMap<PathBuf, Vec<u8>>,
) {
    let Ok(directory_entries) = std::fs::read_dir(directory) else {
        return;
    };
    for directory_entry in directory_entries.flatten() {
        let Ok(entry_file_type) = directory_entry.file_type() else {
            continue;
        };
        let entry_name = directory_entry.file_name().to_string_lossy().into_owned();
        let entry_path = directory_entry.path();
        if entry_file_type.is_dir() {
            if !is_a_directory_holding_no_node_code(&entry_path, &entry_name) {
                read_every_node_code_file_under(
                    project_directory,
                    &entry_path,
                    node_code_files_by_path,
                );
            }
        } else if is_a_node_code_file(&entry_name)
            && let Ok(contents) = std::fs::read(&entry_path)
        {
            let path_in_the_project = entry_path
                .strip_prefix(project_directory)
                .map_or_else(|_| entry_path.clone(), Path::to_path_buf);
            node_code_files_by_path.insert(path_in_the_project, contents);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;
    use streamlib_runtime_client_contract::process_umask_kept_from_iceoryx2_listener_binds::create_directory_and_its_missing_parents_at_the_process_umask;

    fn a_project_holding(files: &[(&str, &str)]) -> tempfile::TempDir {
        let project_directory = a_temporary_directory_at_owner_only_mode().unwrap();
        for (path, contents) in files {
            let file_path = project_directory.path().join(path);
            create_directory_and_its_missing_parents_at_the_process_umask(
                file_path.parent().unwrap(),
            )
            .unwrap();
            std::fs::write(file_path, contents).unwrap();
        }
        project_directory
    }

    #[test]
    fn an_edit_of_a_node_file_or_a_dependency_file_changes_the_node_code() {
        let project = a_project_holding(&[
            ("nodes/blur.py", "class Blur: pass\n"),
            ("pyproject.toml", "[project]\nname = \"p\"\n"),
        ]);
        let before = ProjectNodeCodeAsRead::of_the_project_at(project.path());
        std::fs::write(project.path().join("nodes/blur.py"), "class Blur: x = 1\n").unwrap();
        let after_the_node_edit = ProjectNodeCodeAsRead::of_the_project_at(project.path());
        std::fs::write(
            project.path().join("pyproject.toml"),
            "[project]\nname = \"q\"\n",
        )
        .unwrap();
        let after_the_dependency_edit = ProjectNodeCodeAsRead::of_the_project_at(project.path());

        assert_ne!(before, after_the_node_edit);
        assert_ne!(after_the_node_edit, after_the_dependency_edit);
    }

    #[test]
    fn a_graph_document_an_asset_or_a_venv_edit_leaves_the_node_code_as_it_was() {
        let project = a_project_holding(&[
            ("nodes/blur.py", "class Blur: pass\n"),
            ("comps/main.comp.json", "{}"),
            (".venv/pyvenv.cfg", "home = /usr\n"),
            (".venv/lib/site.py", "x = 1\n"),
        ]);
        let before = ProjectNodeCodeAsRead::of_the_project_at(project.path());
        std::fs::write(
            project.path().join("comps/main.comp.json"),
            "{\"nodes\": []}",
        )
        .unwrap();
        std::fs::write(project.path().join(".venv/lib/site.py"), "x = 2\n").unwrap();
        std::fs::write(project.path().join("media.png"), "not node code").unwrap();

        assert_eq!(
            before,
            ProjectNodeCodeAsRead::of_the_project_at(project.path())
        );
    }

    #[test]
    fn a_new_node_file_changes_the_node_code() {
        let project = a_project_holding(&[("nodes/blur.py", "class Blur: pass\n")]);
        let before = ProjectNodeCodeAsRead::of_the_project_at(project.path());
        std::fs::write(
            project.path().join("nodes/sharpen.py"),
            "class Sharpen: pass\n",
        )
        .unwrap();

        assert_ne!(
            before,
            ProjectNodeCodeAsRead::of_the_project_at(project.path())
        );
    }

    const A_SHADER_NODE_FILE: &str = "from tatolab.sdk import Texture, node\n\n\n\
        @node.meta(description=\"Tint a picture.\")\n\
        @node.shader(\"\"\"\nfloat4 Tint(ImageInput image) { return image.pixel; }\n\"\"\")\n\
        def Tint(image: Texture) -> Texture: ...\n";

    /// What a reload of a project holding `files` finds changed once `path` holds `contents`.
    fn shader_node_modules_changed_once(
        files: &[(&str, &str)],
        path: &str,
        contents: &str,
    ) -> Option<Vec<String>> {
        let project = a_project_holding(files);
        let before = ProjectNodeCodeAsRead::of_the_project_at(project.path());
        std::fs::write(project.path().join(path), contents).unwrap();
        ProjectNodeCodeAsRead::of_the_project_at(project.path())
            .the_shader_node_modules_alone_changed_since(&before)
            .map(|modules| modules.into_iter().collect())
    }

    #[test]
    fn an_edit_of_a_file_of_shader_nodes_alone_names_its_module() {
        let edited = A_SHADER_NODE_FILE.replace("image.pixel", "image.pixel * 0.5");
        let files = [
            ("nodes/__init__.py", ""),
            ("nodes/tint.py", A_SHADER_NODE_FILE),
            ("nodes/tinted.py", "class Tinted: pass\n"),
            ("imports/looks/looks/tint.py", "from .tint import Tint\n"),
        ];

        assert_eq!(
            shader_node_modules_changed_once(&files, "nodes/tint.py", &edited),
            Some(vec!["nodes.tint".to_string()])
        );
        assert_eq!(
            shader_node_modules_changed_once(&files, "nodes/tint.py", A_SHADER_NODE_FILE),
            Some(Vec::new())
        );
        assert_eq!(
            shader_node_modules_changed_once(&files, "nodes/new_look.py", A_SHADER_NODE_FILE),
            Some(vec!["nodes.new_look".to_string()])
        );
    }

    #[test]
    fn an_edit_a_node_interpreter_may_run_the_code_of_takes_a_load() {
        let edited = A_SHADER_NODE_FILE.replace("image.pixel", "image.pixel * 0.5");
        let a_process_node_beside_it =
            format!("{edited}\n\n@node(execution=\"reactive\")\ndef Counter(): ...\n");
        let alone = [("nodes/tint.py", A_SHADER_NODE_FILE)];
        let named_by_another = [
            ("nodes/tint.py", A_SHADER_NODE_FILE),
            ("nodes/counter.py", "from . import (\n    tint,\n)\n"),
        ];
        let in_an_import = [("imports/looks/looks/tint.py", A_SHADER_NODE_FILE)];

        for (files, path, contents) in [
            (
                &alone[..],
                "nodes/tint.py",
                a_process_node_beside_it.as_str(),
            ),
            (&alone[..], "pyproject.toml", "[project]\n"),
            (&named_by_another[..], "nodes/tint.py", edited.as_str()),
            (
                &in_an_import[..],
                "imports/looks/looks/tint.py",
                edited.as_str(),
            ),
        ] {
            assert_eq!(
                shader_node_modules_changed_once(files, path, contents),
                None,
                "{path} of {files:?}"
            );
        }
        assert_eq!(
            shader_node_modules_changed_once(
                &[("nodes/tint.py", a_process_node_beside_it.as_str())],
                "nodes/tint.py",
                &edited
            ),
            None,
            "a node the file declared before may still run"
        );
    }

    #[test]
    fn a_file_of_shader_nodes_taken_out_takes_a_load() {
        let project = a_project_holding(&[("nodes/tint.py", A_SHADER_NODE_FILE)]);
        let before = ProjectNodeCodeAsRead::of_the_project_at(project.path());
        std::fs::remove_file(project.path().join("nodes/tint.py")).unwrap();

        assert_eq!(
            ProjectNodeCodeAsRead::of_the_project_at(project.path())
                .the_shader_node_modules_alone_changed_since(&before),
            None
        );
    }
}
