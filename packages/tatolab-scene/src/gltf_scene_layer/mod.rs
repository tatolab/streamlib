// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A glTF or GLB scene read into one USD layer, as USDA text: its node hierarchy as `Xform`
//! prims with their transforms, each triangle primitive as a `Mesh` with its points, faces,
//! normals, texture coordinates and tangents bound to its material, its metallic-roughness materials as
//! Preview Surface materials reading its images, its cameras and punctual lights, and its first
//! animation as time samples.

mod gltf_animations;
mod gltf_cameras_and_lights;
mod gltf_material_extensions;
mod gltf_materials;
mod gltf_morph_targets;
mod gltf_skins;
mod gltf_texture_placement;

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet};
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

pub use gltf_materials::{GLTF_MATERIALS_SCOPE, material_prim_path};
pub use gltf_morph_targets::BLEND_SHAPE_WEIGHT_NAMESPACE;

/// The glTF or GLB file at `path`, as a USDA layer, writing the images it embeds into
/// `scratch_folder` for its textures to read.
pub fn usda_of_the_gltf_scene(path: &Path, scratch_folder: &Path) -> Result<String, SceneRefusal> {
    let unreadable = |reason: String| SceneRefusal::unreadable(path, reason);
    let gltf::Gltf { document, blob } = gltf_file(path)?;
    let buffers = bytes_of_each_buffer(&document, blob.as_deref(), path)?;
    let images = gltf_materials::image_files(&document, &buffers, path, scratch_folder)
        .map_err(unreadable)?;
    let materials = gltf_materials::read_materials(&document, &images).map_err(unreadable)?;
    let mut layer = UsdaLayer {
        coordinate_sets_of_each_material: materials
            .iter()
            .map(gltf_materials::ReadMaterial::coordinate_sets)
            .collect(),
        animation: gltf_animations::Animation::first_of(&document, &buffers),
        ..UsdaLayer::default()
    };
    layer.write_header();
    layer
        .prim("Xform", GLTF_SCENE_ROOT_PRIM, 0, |layer| {
            let Some(scene) = document
                .default_scene()
                .or_else(|| document.scenes().next())
            else {
                return Ok(());
            };
            let mut names = HashSet::from([GLTF_MATERIALS_SCOPE.to_owned()]);
            layer.skins = gltf_skins::Skins::of(&document, &scene, &mut names);
            let root = format!("/{GLTF_SCENE_ROOT_PRIM}");
            scene
                .nodes()
                .try_for_each(|node| layer.write_node(&node, &buffers, &root, 1, &mut names))?;
            layer.write_skeletons(&document, &buffers, 1)?;
            layer.write_materials(&materials, 1)
        })
        .map_err(unreadable)?;
    Ok(layer.text)
}

/// How long the first animation of the glTF or GLB file at `path` is, in seconds, or `None` where
/// it moves nothing.
pub fn animation_length_of_the_gltf_scene(path: &Path) -> Result<Option<f64>, SceneRefusal> {
    let gltf::Gltf { document, blob } = gltf_file(path)?;
    if document.animations().len() == 0 {
        return Ok(None);
    }
    let buffers = bytes_of_each_buffer(&document, blob.as_deref(), path)?;
    Ok(gltf_animations::Animation::first_of(&document, &buffers).length())
}

fn gltf_file(path: &Path) -> Result<gltf::Gltf, SceneRefusal> {
    let bytes = std::fs::read(path).map_err(|failure| SceneRefusal::unreadable(path, failure))?;
    gltf::Gltf::from_slice(&bytes).map_err(|failure| SceneRefusal::unreadable(path, failure))
}

fn bytes_of_each_buffer<'blob>(
    document: &gltf::Document,
    blob: Option<&'blob [u8]>,
    path: &Path,
) -> Result<Vec<Cow<'blob, [u8]>>, SceneRefusal> {
    document
        .buffers()
        .map(|buffer| buffer_bytes(&buffer, blob, path))
        .collect::<Result<Vec<_>, String>>()
        .map_err(|reason| SceneRefusal::unreadable(path, reason))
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

/// The node whose mesh's primitives are being written: its path, the name of each of its
/// mesh's morph targets, and the path of its skin's skeleton, if it is skinned.
struct MeshHolder<'node> {
    node_path: &'node str,
    target_names: &'node [String],
    skeleton_path: Option<&'node str>,
}

/// USDA text being written. Writing to a `String` cannot fail, so the writers below drop
/// `write!`'s result.
#[derive(Default)]
struct UsdaLayer {
    text: String,
    /// Whether a primitive without a material was written, so the default one is bound.
    binds_the_default_material: bool,
    /// The sets of texture coordinates each material reads, by its index.
    coordinate_sets_of_each_material: Vec<BTreeSet<u32>>,
    /// The file's skins, and where their skeletons are written.
    skins: gltf_skins::Skins,
    /// The path each node was written at, by its index, which names a skin's joints.
    node_paths: HashMap<usize, String>,
    /// What the file's first animation moves.
    animation: gltf_animations::Animation,
}

impl UsdaLayer {
    fn write_header(&mut self) {
        let _ = writeln!(
            self.text,
            "#usda 1.0\n(\n    defaultPrim = \"{GLTF_SCENE_ROOT_PRIM}\"\n    metersPerUnit = 1\n    upAxis = \"Y\""
        );
        if let Some(length) = self.animation.length() {
            let rate = gltf_animations::TIME_CODES_PER_SECOND;
            let _ = writeln!(
                self.text,
                "    timeCodesPerSecond = {rate}\n    startTimeCode = 0\n    endTimeCode = {}",
                length * rate
            );
        }
        self.text.push_str(")\n\n");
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

    /// One `def <type_name> "<name>"` prim at `depth` applying `api_schemas`, its body written by
    /// `body`.
    fn prim_with_api_schemas(
        &mut self,
        type_name: &str,
        name: &str,
        api_schemas: &str,
        depth: usize,
        body: impl FnOnce(&mut Self) -> Result<(), String>,
    ) -> Result<(), String> {
        let _ = writeln!(
            self.text,
            "{}def {type_name} \"{name}\" (\n{}prepend apiSchemas = [\"{api_schemas}\"]\n{})\n{}{{",
            Indent(depth),
            Indent(depth + 1),
            Indent(depth),
            Indent(depth)
        );
        body(self)?;
        let _ = writeln!(self.text, "{}}}", Indent(depth));
        Ok(())
    }

    /// A primvar-like array at `depth`, as `list` writes it between brackets, then its
    /// `elementSize`, how many values each element takes, where it is given, and its
    /// `interpolation`.
    fn list_with_interpolation<T>(
        &mut self,
        depth: usize,
        declaration: &str,
        element_size: Option<usize>,
        interpolation: &str,
        items: impl IntoIterator<Item = T>,
        item: impl FnMut(&mut String, T),
    ) {
        self.list(depth, declaration, ['[', ']'], items, item);
        // `list` ends its line; the metadata goes in parentheses after the value.
        self.text.pop();
        self.text.push_str(" (\n");
        if let Some(size) = element_size {
            let _ = writeln!(self.text, "{}elementSize = {size}", Indent(depth + 1));
        }
        let _ = writeln!(
            self.text,
            "{}interpolation = \"{interpolation}\"\n{})",
            Indent(depth + 1),
            Indent(depth)
        );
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
        parent_path: &str,
        depth: usize,
        sibling_names: &mut HashSet<String>,
    ) -> Result<(), String> {
        if depth > GLTF_DEEPEST_NODE_NESTING {
            return Err(format!(
                "its node hierarchy nests deeper than {GLTF_DEEPEST_NODE_NESTING} levels, or loops back on itself"
            ));
        }
        let name = unique_prim_name(node.name(), "Node", node.index(), sibling_names);
        let path = format!("{parent_path}/{name}");
        self.node_paths.insert(node.index(), path.clone());
        self.prim("Xform", &name, depth, |layer| {
            let inner = depth + 1;
            // A joint nothing is drawn under only poses its skeleton, which animates on its own.
            let moves = layer.animation.places(node.index())
                && gltf_animations::holds_something_drawn(node, GLTF_DEEPEST_NODE_NESTING - depth);
            if moves {
                layer.write_animated_transform(node, inner);
            } else {
                layer.write_transform(node, inner);
            }
            let mut child_names = HashSet::new();
            if let Some(camera) = node.camera() {
                layer.write_camera(&camera, inner, &mut child_names)?;
            }
            if let Some(light) = node.light() {
                layer.write_light(&light, inner, &mut child_names)?;
            }
            if let Some(mesh) = node.mesh() {
                let target_names = gltf_morph_targets::target_names(&mesh);
                layer.write_blend_shape_weights(node, &mesh, &target_names, inner);
                layer.write_animated_weights(node.index(), &target_names, inner);
                // A skinned mesh is placed by its skin's joints, not by the node that holds it.
                let skeleton_path = node
                    .skin()
                    .and_then(|skin| layer.skins.skeleton_path(&skin));
                let holder = MeshHolder {
                    node_path: &path,
                    target_names: &target_names,
                    skeleton_path: skeleton_path.as_deref(),
                };
                for primitive in mesh.primitives() {
                    layer.write_primitive(&primitive, buffers, &holder, inner, &mut child_names)?;
                }
            }
            node.children().try_for_each(|child| {
                layer.write_node(&child, buffers, &path, inner, &mut child_names)
            })
        })
    }

    /// `node`'s transform as the file rests, at `depth`.
    fn write_transform(&mut self, node: &gltf::Node, depth: usize) {
        // glTF's matrix is column-major, and USD writes a `matrix4d` row by row with the
        // translation in its last row: glTF's columns, in order.
        let columns = node.transform().matrix();
        self.list(
            depth,
            "matrix4d xformOp:transform",
            ['(', ')'],
            columns,
            |text, [x, y, z, w]| {
                let _ = write!(text, "({x}, {y}, {z}, {w})");
            },
        );
        self.line(
            depth,
            "uniform token[] xformOpOrder = [\"xformOp:transform\"]",
        );
    }

    /// One triangle primitive as a `Mesh` under the node `holder` describes.
    fn write_primitive(
        &mut self,
        primitive: &gltf::Primitive,
        buffers: &[Cow<'_, [u8]>],
        holder: &MeshHolder<'_>,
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
        let normals: Option<Vec<[f32; 3]>> = reader
            .read_normals()
            .map(Iterator::collect)
            .filter(|normals: &Vec<[f32; 3]>| normals.len() == points.len());
        let material = primitive.material();
        // The first set, which a renderer reads where a material names none, and each other its
        // material reads. glTF's texture coordinates start at an image's top left, and USD's at its
        // bottom left.
        let sets = material
            .index()
            .and_then(|index| self.coordinate_sets_of_each_material.get(index));
        let texture_coordinates: Vec<(u32, Vec<[f32; 2]>)> = std::iter::once(0)
            .chain(sets.into_iter().flatten().copied().filter(|&set| set != 0))
            .filter_map(|set| {
                let read = reader.read_tex_coords(set)?.into_f32();
                let coordinates: Vec<[f32; 2]> = read.map(|[u, v]| [u, 1.0 - v]).collect();
                (coordinates.len() == points.len()).then_some((set, coordinates))
            })
            .collect();
        // A glTF tangent's `w` is MikkTSpace's for the coordinates with `v` running up, as
        // Blender exports it, so it says which way USD's `t` runs as it is.
        let tangents: Option<Vec<[f32; 4]>> = reader
            .read_tangents()
            .map(Iterator::collect)
            .filter(|tangents: &Vec<[f32; 4]>| tangents.len() == points.len());
        let name = unique_prim_name(None, "Mesh", primitive.index(), sibling_names);
        let mesh_path = format!("{}/{name}", holder.node_path);
        // A primitive with no material has glTF's default one, whose base color is white.
        let [red, green, blue, _] = material.pbr_metallic_roughness().base_color_factor();
        let material_path = material_prim_path(material.index());
        self.binds_the_default_material |= material.index().is_none();
        self.prim_with_api_schemas("Mesh", &name, "MaterialBindingAPI", depth, |layer| {
            let inner = depth + 1;
            layer.line(inner, "uniform token subdivisionScheme = \"none\"");
            if material.double_sided() {
                layer.line(inner, "uniform bool doubleSided = 1");
            }
            layer.line(inner, format_args!("rel material:binding = <{material_path}>"));
            layer.list(inner, "point3f[] points", ['[', ']'], &points, |text, [x, y, z]| {
                let _ = write!(text, "({x}, {y}, {z})");
            });
            layer.list(inner, "int[] faceVertexCounts", ['[', ']'], 0..indices.len() / 3, |text, _| {
                text.push('3');
            });
            layer.list(inner, "int[] faceVertexIndices", ['[', ']'], &indices, |text, index| {
                let _ = write!(text, "{index}");
            });
            if let Some(normals) = &normals {
                layer.list_with_interpolation(inner, "normal3f[] normals", None, "vertex", normals, |text, [x, y, z]| {
                    let _ = write!(text, "({x}, {y}, {z})");
                });
            }
            for (set, coordinates) in &texture_coordinates {
                let declared = format!("texCoord2f[] primvars:{}", gltf_texture_placement::primvar_of_the_set(*set));
                layer.list_with_interpolation(inner, &declared, None, "vertex", coordinates, |text, [s, t]| {
                    let _ = write!(text, "({s}, {t})");
                });
            }
            if let Some(tangents) = &tangents {
                layer.list_with_interpolation(inner, "float4[] primvars:tangents", None, "vertex", tangents, |text, [x, y, z, w]| {
                    let _ = write!(text, "({x}, {y}, {z}, {w})");
                });
            }
            layer.line(
                inner,
                format_args!(
                    "color3f[] primvars:displayColor = [({red}, {green}, {blue})] (\n{}interpolation = \"constant\"\n{})",
                    Indent(inner + 1),
                    Indent(inner)
                ),
            );
            if let Some(skeleton_path) = holder.skeleton_path {
                layer.write_skin_binding(&reader, skeleton_path, points.len(), inner)?;
            }
            layer.write_blend_shapes(&reader, holder.target_names, &mesh_path, points.len(), inner)
        })
    }
}

/// `name` made a USD prim name, unique among `taken`: letters, digits and `_`, not starting
/// with a digit; `fallback` and the index when glTF gives none.
pub(crate) fn unique_prim_name(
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
