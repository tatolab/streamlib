// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A glTF or GLB scene read into one USD layer, as USDA text: its node hierarchy as `Xform`
//! prims with their transforms, each triangle primitive as a `Mesh` with its points, faces and
//! its material's base colour.

use std::borrow::Cow;
use std::collections::HashSet;
use std::fmt::{self, Display, Write as _};
use std::path::Path;

use base64::Engine as _;

use crate::scene_refusal::SceneRefusal;

/// The prim every glTF scene's nodes are placed under, and the layer's default prim.
pub const GLTF_SCENE_ROOT_PRIM: &str = "Scene";

/// The deepest node nesting a glTF file may have. A hierarchy that loops back on itself would
/// otherwise recurse until the stack overflows, taking the node's interpreter with it.
const GLTF_DEEPEST_NODE_NESTING: usize = 256;

/// How much of a data URI a refusal quotes.
const DATA_URI_CHARACTERS_QUOTED: usize = 48;

/// The glTF or GLB file at `path`, as a USDA layer.
pub fn usda_of_the_gltf_scene(path: &Path) -> Result<String, SceneRefusal> {
    let unreadable = |reason: String| SceneRefusal::unreadable(path, reason);
    let bytes = std::fs::read(path).map_err(|failure| unreadable(failure.to_string()))?;
    let gltf::Gltf { document, blob } =
        gltf::Gltf::from_slice(&bytes).map_err(|failure| unreadable(failure.to_string()))?;
    let buffers = document
        .buffers()
        .map(|buffer| buffer_bytes(&buffer, blob.as_deref(), path))
        .collect::<Result<Vec<_>, String>>()
        .map_err(unreadable)?;
    let mut layer = UsdaLayer::default();
    layer.write_header();
    layer
        .prim("Xform", GLTF_SCENE_ROOT_PRIM, 0, |layer| {
            let Some(scene) = document
                .default_scene()
                .or_else(|| document.scenes().next())
            else {
                return Ok(());
            };
            let mut names = HashSet::new();
            scene
                .nodes()
                .try_for_each(|node| layer.write_node(&node, &buffers, 1, &mut names))
        })
        .map_err(unreadable)?;
    Ok(layer.text)
}

/// The bytes of one glTF buffer: the GLB's binary chunk as it is, a base64 data URI decoded, or
/// the file beside the `.gltf` it names. Hand-resolved rather than through gltf's `import`
/// feature, which would bring in an image decoder this layer never uses.
fn buffer_bytes<'blob>(
    buffer: &gltf::Buffer,
    blob: Option<&'blob [u8]>,
    gltf_path: &Path,
) -> Result<Cow<'blob, [u8]>, String> {
    match buffer.source() {
        gltf::buffer::Source::Bin => blob
            .map(Cow::Borrowed)
            .ok_or_else(|| "its binary buffer is missing from the GLB".to_owned()),
        gltf::buffer::Source::Uri(uri) => {
            if let Some(data) = uri.strip_prefix("data:") {
                let (_, encoded) = data.split_once(";base64,").ok_or_else(|| {
                    format!("its buffer's data URI is not base64: {}", quoted(uri))
                })?;
                base64::engine::general_purpose::STANDARD
                    .decode(encoded)
                    .map(Cow::Owned)
                    .map_err(|failure| format!("its buffer's data URI does not decode: {failure}"))
            } else {
                let beside = gltf_path.parent().unwrap_or(Path::new(".")).join(uri);
                std::fs::read(&beside).map(Cow::Owned).map_err(|failure| {
                    format!(
                        "its buffer {} could not be read: {failure}",
                        beside.display()
                    )
                })
            }
        }
    }
}

fn quoted(text: &str) -> &str {
    text.char_indices()
        .nth(DATA_URI_CHARACTERS_QUOTED)
        .map_or(text, |(end, _)| &text[..end])
}

/// Four spaces for each level of nesting.
struct Indent(usize);

impl Display for Indent {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        (0..self.0).try_for_each(|_| formatter.write_str("    "))
    }
}

/// USDA text being written. Writing to a `String` cannot fail, so the writers below drop
/// `write!`'s result.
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

    /// One `def <type_name> "<name>"` prim at `depth`, its body written by `body`.
    fn prim(
        &mut self,
        type_name: &str,
        name: &str,
        depth: usize,
        body: impl FnOnce(&mut Self) -> Result<(), String>,
    ) -> Result<(), String> {
        let _ = writeln!(
            self.text,
            "{}def {type_name} \"{name}\"\n{}{{",
            Indent(depth),
            Indent(depth)
        );
        body(self)?;
        let _ = writeln!(self.text, "{}}}", Indent(depth));
        Ok(())
    }

    /// One property at `depth`: `declaration = ` then `items` between `open` and `close`,
    /// separated by commas, each written straight into the text by `item`.
    fn list<T>(
        &mut self,
        depth: usize,
        declaration: &str,
        [open, close]: [char; 2],
        items: impl IntoIterator<Item = T>,
        mut item: impl FnMut(&mut String, T),
    ) {
        let _ = write!(self.text, "{}{declaration} = {open}", Indent(depth));
        for (index, value) in items.into_iter().enumerate() {
            if index > 0 {
                self.text.push_str(", ");
            }
            item(&mut self.text, value);
        }
        self.text.push(close);
        self.text.push('\n');
    }

    fn line(&mut self, depth: usize, line: impl Display) {
        let _ = writeln!(self.text, "{}{line}", Indent(depth));
    }

    fn write_node(
        &mut self,
        node: &gltf::Node,
        buffers: &[Cow<'_, [u8]>],
        depth: usize,
        sibling_names: &mut HashSet<String>,
    ) -> Result<(), String> {
        if depth > GLTF_DEEPEST_NODE_NESTING {
            return Err(format!(
                "its node hierarchy nests deeper than {GLTF_DEEPEST_NODE_NESTING} levels, or loops back on itself"
            ));
        }
        let name = unique_prim_name(node.name(), "Node", node.index(), sibling_names);
        self.prim("Xform", &name, depth, |layer| {
            let inner = depth + 1;
            // glTF's matrix is column-major, and USD writes a `matrix4d` row by row with the
            // translation in its last row: glTF's columns, in order.
            let columns = node.transform().matrix();
            layer.list(
                inner,
                "matrix4d xformOp:transform",
                ['(', ')'],
                columns,
                |text, [x, y, z, w]| {
                    let _ = write!(text, "({x}, {y}, {z}, {w})");
                },
            );
            layer.line(
                inner,
                "uniform token[] xformOpOrder = [\"xformOp:transform\"]",
            );
            let mut child_names = HashSet::new();
            if let Some(mesh) = node.mesh() {
                for primitive in mesh.primitives() {
                    layer.write_primitive(&primitive, buffers, inner, &mut child_names)?;
                }
            }
            node.children()
                .try_for_each(|child| layer.write_node(&child, buffers, inner, &mut child_names))
        })
    }

    fn write_primitive(
        &mut self,
        primitive: &gltf::Primitive,
        buffers: &[Cow<'_, [u8]>],
        depth: usize,
        sibling_names: &mut HashSet<String>,
    ) -> Result<(), String> {
        if primitive.mode() != gltf::mesh::Mode::Triangles {
            return Ok(());
        }
        let reader = primitive.reader(|buffer| buffers.get(buffer.index()).map(|bytes| &**bytes));
        let Some(positions) = reader.read_positions() else {
            return Ok(());
        };
        let points: Vec<[f32; 3]> = positions.collect();
        let point_count = u32::try_from(points.len()).map_err(|_| {
            format!(
                "a primitive has {} points, more than USD indexes",
                points.len()
            )
        })?;
        let indices: Vec<u32> = match reader.read_indices() {
            Some(indices) => indices.into_u32().collect(),
            None => (0..point_count).collect(),
        };
        if !indices.len().is_multiple_of(3) {
            return Err(format!(
                "a triangle primitive has {} indices, which is not a whole number of triangles",
                indices.len()
            ));
        }
        if let Some(out_of_range) = indices.iter().find(|&&index| index >= point_count) {
            return Err(format!(
                "a primitive's index {out_of_range} is past its {point_count} points"
            ));
        }
        let name = unique_prim_name(None, "Mesh", primitive.index(), sibling_names);
        // A primitive with no material has glTF's default one, whose base colour is white.
        let [red, green, blue, _] = primitive
            .material()
            .pbr_metallic_roughness()
            .base_color_factor();
        self.prim("Mesh", &name, depth, |layer| {
            let inner = depth + 1;
            layer.line(inner, "uniform token subdivisionScheme = \"none\"");
            layer.list(inner, "point3f[] points", ['[', ']'], &points, |text, [x, y, z]| {
                let _ = write!(text, "({x}, {y}, {z})");
            });
            layer.list(inner, "int[] faceVertexCounts", ['[', ']'], 0..indices.len() / 3, |text, _| {
                text.push('3');
            });
            layer.list(inner, "int[] faceVertexIndices", ['[', ']'], &indices, |text, index| {
                let _ = write!(text, "{index}");
            });
            layer.line(
                inner,
                format_args!(
                    "color3f[] primvars:displayColor = [({red}, {green}, {blue})] (\n{}interpolation = \"constant\"\n{})",
                    Indent(inner + 1),
                    Indent(inner)
                ),
            );
            Ok(())
        })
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
    if base.chars().all(|character| character == '_') {
        base = format!("{fallback}_{index}");
    }
    if base.starts_with(|character: char| character.is_ascii_digit()) {
        base.insert(0, '_');
    }
    let mut candidate = base.clone();
    let mut suffix = 1;
    while taken.contains(&candidate) {
        candidate = format!("{base}_{suffix}");
        suffix += 1;
    }
    taken.insert(candidate.clone());
    candidate
}

#[cfg(test)]
mod tests;
