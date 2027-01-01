// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A new node file's starting content, rendered from one of the templates the SDK carries beside
//! the new project scaffold.

use streamlib_control_contract::NewNodeFileStartingPoint;

/// One of the SDK's node file templates.
struct NewNodeFileTemplate {
    /// The template file's content.
    source: &'static str,
    /// The node it declares, each place of the name renamed on render after the file.
    node_name: &'static str,
    /// The other names the file holds at its top level or binds for the node, in the order it
    /// first names them, which the node cannot take.
    names_the_node_cannot_take: &'static [&'static str],
}

/// A node written as one Python function in the current `tatolab.sdk` idiom.
const PYTHON_NODE_TEMPLATE: NewNodeFileTemplate = NewNodeFileTemplate {
    source: include_str!("../../../sdk/tatolab-sdk/node_file_template/new_node.py"),
    node_name: "NewNode",
    names_the_node_cannot_take: &[
        "Annotated",
        "Callable",
        "Description",
        "Input",
        "InputPin",
        "NumberRange",
        "OutputPin",
        "RuntimeContextLimitedAccess",
        "StreamDelivery",
        "Texture",
        "node",
        "Frame",
    ],
};

/// A picture effect: a shader node of one picture and one setting.
const PICTURE_EFFECT_TEMPLATE: NewNodeFileTemplate = NewNodeFileTemplate {
    source: include_str!("../../../sdk/tatolab-sdk/node_file_template/new_picture_effect.py"),
    node_name: "NewPictureEffect",
    names_the_node_cannot_take: &[
        "Annotated",
        "Description",
        "NumberRange",
        "Texture",
        "node",
        "ImageInput",
    ],
};

impl NewNodeFileTemplate {
    fn of(starting_point: NewNodeFileStartingPoint) -> &'static Self {
        match starting_point {
            NewNodeFileStartingPoint::PythonNode => &PYTHON_NODE_TEMPLATE,
            NewNodeFileStartingPoint::PictureEffect => &PICTURE_EFFECT_TEMPLATE,
        }
    }
}

/// The repository's license header the templates carry, which a person's file never does.
const NEW_NODE_FILE_TEMPLATE_LICENSE_HEADER: &str =
    "# Copyright (c) 2025 Tatolab LLC\n# SPDX-License-Identifier: GPL-3.0-only\n\n";

const PYTHON_SOURCE_FILE_SUFFIX: &str = ".py";

/// Python's hard keywords, none of which names a module or a function.
const PYTHON_KEYWORDS: &[&str] = &[
    "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class", "continue",
    "def", "del", "elif", "else", "except", "finally", "for", "from", "global", "if", "import",
    "in", "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return", "try", "while",
    "with", "yield",
];

/// A new node file rendered for one path of a project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NewNodeFileRenderedFromTheTemplate {
    /// The node type the file declares, `<module>:<function>`, as `add_node` takes it.
    pub(crate) node_type: String,
    /// The file's content.
    pub(crate) content: String,
}

fn is_a_python_identifier(name: &str) -> bool {
    let mut characters = name.chars();
    characters
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && characters.all(|rest| rest.is_ascii_alphanumeric() || rest == '_')
        && !PYTHON_KEYWORDS.contains(&name)
}

/// `invert` → `Invert`, `edge_glow` → `EdgeGlow`.
fn node_name_for_a_module_named(module_file_stem: &str) -> String {
    module_file_stem
        .split('_')
        .filter(|word| !word.is_empty())
        .map(|word| {
            let mut characters = word.chars();
            characters
                .next()
                .map(|first| first.to_ascii_uppercase().to_string() + characters.as_str())
                .unwrap_or_default()
        })
        .collect()
}

/// The template of `starting_point` rendered for a new Python file at `path_in_project`, its node
/// named after the file: `nodes/edge_glow.py` declares `nodes.edge_glow:EdgeGlow`. Refused, with why,
/// for a path that is not an importable Python module whose name gives a node name.
pub(crate) fn render_the_new_node_file_template_for(
    path_in_project: &str,
    starting_point: NewNodeFileStartingPoint,
) -> Result<NewNodeFileRenderedFromTheTemplate, String> {
    let module_path = path_in_project
        .strip_suffix(PYTHON_SOURCE_FILE_SUFFIX)
        .ok_or_else(|| format!("`{path_in_project}` is not a Python file; name it `<name>.py`"))?;
    let module_path_segments: Vec<&str> = module_path.split('/').collect();
    if let Some(not_importable) = module_path_segments
        .iter()
        .find(|segment| !is_a_python_identifier(segment))
    {
        return Err(format!(
            "`{path_in_project}` is not importable as a Python module: `{not_importable}` is \
             not a Python identifier; use letters, digits and `_`, not starting with a digit"
        ));
    }
    let module_file_stem = module_path_segments[module_path_segments.len() - 1];
    if module_file_stem.starts_with("__") && module_file_stem.ends_with("__") {
        return Err(format!(
            "`{path_in_project}` is a module Python reserves, never a node file"
        ));
    }
    let node_name = node_name_for_a_module_named(module_file_stem);
    let template = NewNodeFileTemplate::of(starting_point);
    if !is_a_python_identifier(&node_name)
        || template
            .names_the_node_cannot_take
            .contains(&node_name.as_str())
    {
        return Err(format!(
            "`{path_in_project}` would name its node `{node_name}`, which the file cannot \
             declare; choose another file name"
        ));
    }
    let content = template
        .source
        .strip_prefix(NEW_NODE_FILE_TEMPLATE_LICENSE_HEADER)
        .unwrap_or(template.source)
        .replace(template.node_name, &node_name);
    Ok(NewNodeFileRenderedFromTheTemplate {
        node_type: format!("{}:{node_name}", module_path_segments.join(".")),
        content,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVERY_TEMPLATE: [&NewNodeFileTemplate; 2] =
        [&PYTHON_NODE_TEMPLATE, &PICTURE_EFFECT_TEMPLATE];

    fn rendered(path_in_project: &str) -> NewNodeFileRenderedFromTheTemplate {
        render_the_new_node_file_template_for(path_in_project, NewNodeFileStartingPoint::PythonNode)
            .unwrap()
    }

    #[test]
    fn each_template_carries_the_header_and_declares_the_node_its_render_renames() {
        for template in EVERY_TEMPLATE {
            assert!(
                template
                    .source
                    .starts_with(NEW_NODE_FILE_TEMPLATE_LICENSE_HEADER)
            );
            assert_eq!(
                template
                    .source
                    .matches(&format!("\ndef {}", template.node_name))
                    .count(),
                1
            );
        }
    }

    #[test]
    fn each_template_imports_only_names_its_node_cannot_take() {
        for template in EVERY_TEMPLATE {
            let (imports, _) = template
                .source
                .strip_prefix(NEW_NODE_FILE_TEMPLATE_LICENSE_HEADER)
                .and_then(|source| source.split_once("\n\n\n"))
                .expect("the template's imports are one block after its license header");
            let imported: Vec<&str> = imports
                .lines()
                .flat_map(|line| {
                    line.split_once(" import ")
                        .map_or(line, |(_, names)| names)
                        .split(',')
                })
                .map(|name| name.trim().trim_matches(['(', ')']))
                .filter(|name| !name.is_empty())
                .collect();
            assert!(!imported.is_empty());
            for name in imported {
                assert!(
                    template.names_the_node_cannot_take.contains(&name),
                    "{} imports {name}",
                    template.node_name
                );
            }
        }
    }

    #[test]
    fn a_picture_effect_is_a_shader_whose_function_is_named_after_the_file_too() {
        let effect = render_the_new_node_file_template_for(
            "nodes/edge_glow.py",
            NewNodeFileStartingPoint::PictureEffect,
        )
        .unwrap();

        assert_eq!(effect.node_type, "nodes.edge_glow:EdgeGlow");
        assert!(effect.content.contains("\n@node.shader(\n"));
        assert!(
            effect
                .content
                .contains("\nfloat4 EdgeGlow(ImageInput image, float amount)\n")
        );
        assert!(effect.content.contains("\ndef EdgeGlow(\n"));
        assert!(!effect.content.contains("NewPictureEffect"));
        assert!(!effect.content.contains("SPDX-License-Identifier"));
    }

    #[test]
    fn a_node_file_is_rendered_with_its_node_named_after_the_file_and_no_license_header() {
        let rendered = rendered("nodes/edge_glow.py");

        assert_eq!(rendered.node_type, "nodes.edge_glow:EdgeGlow");
        assert!(rendered.content.contains("def EdgeGlow[Frame: Texture](\n"));
        assert!(!rendered.content.contains("NewNode"));
        assert!(!rendered.content.contains("SPDX-License-Identifier"));
        assert!(
            rendered
                .content
                .starts_with("from typing import Annotated, Callable\n")
        );
    }

    #[test]
    fn a_file_at_the_project_root_is_its_own_module() {
        assert_eq!(rendered("invert.py").node_type, "invert:Invert");
    }

    #[test]
    fn a_path_that_is_no_importable_module_or_names_no_usable_node_is_refused() {
        for refused_path in [
            "nodes/invert.txt",
            "nodes/invert",
            "nodes/edge-glow.py",
            "nodes/2x.py",
            "my nodes/invert.py",
            "nodes/class.py",
            "nodes/__init__.py",
            "nodes/texture.py",
            "nodes/frame.py",
            "nodes/none.py",
            "nodes/___.py",
        ] {
            assert!(
                render_the_new_node_file_template_for(
                    refused_path,
                    NewNodeFileStartingPoint::PythonNode
                )
                .is_err(),
                "{refused_path} was rendered"
            );
        }
    }
}
