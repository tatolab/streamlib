// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A glTF or GLB scene read into one USD layer, as USDA text: its node hierarchy as `Xform`
//! prims with their transforms, each triangle primitive as a `Mesh` with its points, faces and
//! its material's base colour.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::Path;

use base64::Engine as _;

use crate::scene_refusal::SceneRefusal;

/// The prim every glTF scene's nodes are placed under, and the layer's default prim.
pub const GLTF_SCENE_ROOT_PRIM: &str = "Scene";

/// The base colour a primitive with no material shows, glTF's own default.
const GLTF_DEFAULT_BASE_COLOUR: [f32; 4] = [1.0, 1.0, 1.0, 1.0];

/// The glTF or GLB file at `path`, as a USDA layer.
pub fn usda_of_the_gltf_scene(path: &Path) -> Result<String, SceneRefusal> {
    let unreadable = |reason: String| SceneRefusal::Unreadable {
        path: path.display().to_string(),
        reason,
    };
    let bytes = std::fs::read(path).map_err(|failure| unreadable(failure.to_string()))?;
    let gltf = gltf::Gltf::from_slice(&bytes).map_err(|failure| unreadable(failure.to_string()))?;
    let buffers = gltf
        .buffers()
        .map(|buffer| buffer_bytes(&buffer, gltf.blob.as_deref(), path))
        .collect::<Result<Vec<_>, String>>()
        .map_err(unreadable)?;
    let mut layer = UsdaLayer::default();
    layer.write_header();
    let _ = writeln!(layer.text, "def Xform \"{GLTF_SCENE_ROOT_PRIM}\"\n{{");
    if let Some(scene) = gltf.default_scene().or_else(|| gltf.scenes().next()) {
        let mut names = HashSet::new();
        for node in scene.nodes() {
            layer
                .write_node(&node, &buffers, 1, &mut names)
                .map_err(unreadable)?;
        }
    }
    layer.text.push_str("}\n");
    Ok(layer.text)
}

fn buffer_bytes(
    buffer: &gltf::Buffer,
    blob: Option<&[u8]>,
    gltf_path: &Path,
) -> Result<Vec<u8>, String> {
    match buffer.source() {
        gltf::buffer::Source::Bin => blob
            .map(<[u8]>::to_vec)
            .ok_or_else(|| "its binary buffer is missing from the GLB".to_owned()),
        gltf::buffer::Source::Uri(uri) => {
            if let Some(data) = uri.strip_prefix("data:") {
                let encoded = data
                    .split_once(";base64,")
                    .map(|(_, encoded)| encoded)
                    .ok_or_else(|| {
                        format!("its buffer's data URI is not base64: {}", truncated(uri))
                    })?;
                base64::engine::general_purpose::STANDARD
                    .decode(encoded)
                    .map_err(|failure| format!("its buffer's data URI does not decode: {failure}"))
            } else {
                let beside = gltf_path
                    .parent()
                    .unwrap_or_else(|| Path::new("."))
                    .join(uri);
                std::fs::read(&beside).map_err(|failure| {
                    format!(
                        "its buffer {} could not be read: {failure}",
                        beside.display()
                    )
                })
            }
        }
    }
}

fn truncated(text: &str) -> &str {
    text.get(..48).unwrap_or(text)
}

#[derive(Default)]
struct UsdaLayer {
    text: String,
}

impl UsdaLayer {
    fn write_header(&mut self) {
        let _ = writeln!(
            self.text,
            "#usda 1.0\n(\n    defaultPrim = \"{GLTF_SCENE_ROOT_PRIM}\"\n    metersPerUnit = 1\n    upAxis = \"Y\"\n)\n"
        );
    }

    fn write_node(
        &mut self,
        node: &gltf::Node,
        buffers: &[Vec<u8>],
        depth: usize,
        sibling_names: &mut HashSet<String>,
    ) -> Result<(), String> {
        let indent = "    ".repeat(depth);
        let name = unique_prim_name(node.name(), "Node", node.index(), sibling_names);
        let _ = writeln!(self.text, "{indent}def Xform \"{name}\"\n{indent}{{");
        let columns = node.transform().matrix();
        let rows = columns
            .iter()
            .map(|column| {
                format!(
                    "({}, {}, {}, {})",
                    column[0], column[1], column[2], column[3]
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        let _ = writeln!(
            self.text,
            "{indent}    matrix4d xformOp:transform = ({rows})"
        );
        let _ = writeln!(
            self.text,
            "{indent}    uniform token[] xformOpOrder = [\"xformOp:transform\"]"
        );
        let mut child_names = HashSet::new();
        if let Some(mesh) = node.mesh() {
            for primitive in mesh.primitives() {
                self.write_primitive(&primitive, buffers, depth + 1, &mut child_names)?;
            }
        }
        for child in node.children() {
            self.write_node(&child, buffers, depth + 1, &mut child_names)?;
        }
        let _ = writeln!(self.text, "{indent}}}");
        Ok(())
    }

    fn write_primitive(
        &mut self,
        primitive: &gltf::Primitive,
        buffers: &[Vec<u8>],
        depth: usize,
        sibling_names: &mut HashSet<String>,
    ) -> Result<(), String> {
        if primitive.mode() != gltf::mesh::Mode::Triangles {
            return Ok(());
        }
        let reader = primitive.reader(|buffer| buffers.get(buffer.index()).map(Vec::as_slice));
        let Some(positions) = reader.read_positions() else {
            return Ok(());
        };
        let points: Vec<[f32; 3]> = positions.collect();
        let indices: Vec<u32> = match reader.read_indices() {
            Some(indices) => indices.into_u32().collect(),
            None => (0..points.len() as u32).collect(),
        };
        if let Some(out_of_range) = indices
            .iter()
            .find(|&&index| index as usize >= points.len())
        {
            return Err(format!(
                "a primitive's index {out_of_range} is past its {} points",
                points.len()
            ));
        }
        let indent = "    ".repeat(depth);
        let name = unique_prim_name(None, "Mesh", primitive.index(), sibling_names);
        let colour = primitive
            .material()
            .index()
            .map(|_| {
                primitive
                    .material()
                    .pbr_metallic_roughness()
                    .base_color_factor()
            })
            .unwrap_or(GLTF_DEFAULT_BASE_COLOUR);
        let _ = writeln!(self.text, "{indent}def Mesh \"{name}\"\n{indent}{{");
        let _ = writeln!(
            self.text,
            "{indent}    uniform token subdivisionScheme = \"none\""
        );
        let points_text = points
            .iter()
            .map(|point| format!("({}, {}, {})", point[0], point[1], point[2]))
            .collect::<Vec<_>>()
            .join(", ");
        let _ = writeln!(self.text, "{indent}    point3f[] points = [{points_text}]");
        let counts = vec!["3"; indices.len() / 3].join(", ");
        let _ = writeln!(self.text, "{indent}    int[] faceVertexCounts = [{counts}]");
        let indices_text = indices[..indices.len() / 3 * 3]
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        let _ = writeln!(
            self.text,
            "{indent}    int[] faceVertexIndices = [{indices_text}]"
        );
        let _ = writeln!(
            self.text,
            "{indent}    color3f[] primvars:displayColor = [({}, {}, {})] (\n{indent}        interpolation = \"constant\"\n{indent}    )",
            colour[0], colour[1], colour[2]
        );
        let _ = writeln!(self.text, "{indent}}}");
        Ok(())
    }
}

/// `name` made a USD prim name, unique among `taken`: letters, digits and `_`, not starting
/// with a digit; `fallback` and the index when glTF gives none.
fn unique_prim_name(
    name: Option<&str>,
    fallback: &str,
    index: usize,
    taken: &mut HashSet<String>,
) -> String {
    let mut base: String = name
        .unwrap_or_default()
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character
            } else {
                '_'
            }
        })
        .collect();
    if base.is_empty() || base.chars().all(|character| character == '_') {
        base = format!("{fallback}_{index}");
    }
    if base.starts_with(|character: char| character.is_ascii_digit()) {
        base.insert(0, '_');
    }
    let mut candidate = base.clone();
    let mut suffix = 1;
    while !taken.insert(candidate.clone()) {
        candidate = format!("{base}_{suffix}");
        suffix += 1;
    }
    candidate
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prim_name_keeps_to_usd_identifiers_and_stays_unique() {
        let mut taken = HashSet::new();
        assert_eq!(
            unique_prim_name(Some("Chair Left"), "Node", 0, &mut taken),
            "Chair_Left"
        );
        assert_eq!(
            unique_prim_name(Some("Chair Left"), "Node", 1, &mut taken),
            "Chair_Left_1"
        );
        assert_eq!(unique_prim_name(Some("3d"), "Node", 2, &mut taken), "_3d");
        assert_eq!(unique_prim_name(None, "Mesh", 4, &mut taken), "Mesh_4");
        assert_eq!(
            unique_prim_name(Some("**"), "Node", 5, &mut taken),
            "Node_5"
        );
    }
}
