// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a renderer draws of a Scene node's stage, read from the composed stage: each mesh
//! triangulated with its normals, texture coordinates and the transform it composes to, the
//! Preview Surface material each is bound to with its textures decoded to RGBA pixels, the
//! lights and the first camera.

mod alike_materials;
pub(crate) mod blend_shapes;
mod built_in_shapes;
mod camera_cards;
mod decoded_textures;
mod drawn_materials;
mod drawn_meshes;
mod face_filter;
pub(crate) mod lights_and_camera;
mod materialx_source;
mod mesh_parts;
mod mesh_tangents;
mod meshes_in_instances;
mod prim_transform;
pub(crate) mod skinning;
mod surface_heights;
mod texture_coordinates;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use openusd::gf::Mat4d;
use openusd::{gf, sdf, usd};

pub use blend_shapes::DrawnBlendShapes;
pub(crate) use blend_shapes::blend_shape_weights_of;
pub(crate) use built_in_shapes::is_drawn_as_a_mesh;
pub(crate) use drawn_materials::{
    CLEARCOAT, CLEARCOAT_ROUGHNESS, DIFFUSE_COLOR, EDITABLE_INPUTS, EMISSIVE_COLOR, EditableInput,
    IOR, METALLIC, NORMAL, OCCLUSION, OPACITY, ROUGHNESS, SPECULAR_COLOR, TRANSLATED_FROM,
    TRANSLATED_FROM_GLTF, bound_material_path, bound_preview_surface, resolved_asset_path,
    texture_feeding,
};
pub(crate) use drawn_meshes::is_invisible;
pub use face_filter::{DrawnBackground, DrawnFace, HEAD_TRANSFORM};
pub(crate) use face_filter::{FACE_ANCHOR, is_face_anchor, meters_per_unit};
pub use materialx_source::{DrawnMaterialX, GivenMaterialXValue, MaterialXImage, MaterialXSource};
pub(crate) use materialx_source::{attribute_giving, given_values, materialx_source_of};
pub(crate) use mesh_tangents::{generated_tangents, tangent_perpendicular_to};
pub use meshes_in_instances::LeftOutOfInstances;
pub use prim_transform::PivotAndAxes;
pub(crate) use prim_transform::{
    OrderEntry, RESET_XFORM_STACK, TRANSFORM_OPERATION_NAMESPACE, XFORM_OP_ORDER, as_it_applies,
    is_a_transform_operation, local_transform_in_order, matrix_with_the_value, operation_matrix,
    order_of, prim_pose, transform_time_span, world_transform, world_transform_at,
};
pub(crate) use skinning::joint_poses_of;
pub use skinning::{DrawnSkin, INFLUENCES_PER_POINT, JOINT_POSE_NAMESPACE};
pub use surface_heights::SurfaceHeights;
pub(crate) use texture_coordinates::CornersReadFor;
pub use texture_coordinates::{TextureCoordinatesRead, TexturePlacement};

use crate::scene_refusal::SceneRefusal;
use mesh_parts::MeshParts;

/// The primvar a texture read takes its coordinates from when it names none.
const DEFAULT_TEXTURE_COORDINATES_PRIMVAR: &str = "st";

/// `path` and each of its ancestors, nearest first, short of the absolute root.
pub(crate) fn ancestors_and_self(path: &sdf::Path) -> impl Iterator<Item = sdf::Path> {
    std::iter::successors(Some(path.clone()), sdf::Path::parent).take_while(|at| !at.is_abs_root())
}

/// The composed value of `prim`'s attribute `name` as a `T`, or `None` where it has none or
/// one of another type.
fn value_of<T>(prim: &usd::Prim, name: &str) -> Option<T>
where
    T: openusd::vt::FromValue,
    <T as TryFrom<openusd::vt::Value>>::Error: Into<openusd::Error>,
{
    prim.attribute(name).get().ok().flatten()
}

/// The composed value of `prim`'s array attribute `name`, empty where it has none or one of
/// another type.
fn array_of<T>(prim: &usd::Prim, name: &str) -> Vec<T>
where
    Vec<T>: openusd::vt::FromValue,
    <Vec<T> as TryFrom<openusd::vt::Value>>::Error: Into<openusd::Error>,
{
    value_of(prim, name).unwrap_or_default()
}

/// The first target of `prim`'s relationship `name`, if it has one.
fn first_target(prim: &usd::Prim, name: &str) -> Option<sdf::Path> {
    prim.relationship(name)
        .targets()
        .ok()
        .and_then(|targets| targets.into_iter().next())
}

/// The composed value of `attribute` as one number, authored as a double or a float.
fn number_of(attribute: &usd::Attribute) -> Option<f64> {
    number_at(attribute, None)
}

/// The value of `attribute` at `time` as one number, authored as a double or a float; its
/// default value where `time` is `None`.
pub(crate) fn number_at(attribute: &usd::Attribute, time: Option<usd::TimeCode>) -> Option<f64> {
    match attribute.get_at::<f64>(time) {
        Ok(Some(double)) => Some(double),
        _ => attribute.get_at::<f32>(time).ok().flatten().map(f64::from),
    }
}

/// The composed value of `attribute` as a bool.
fn bool_of(attribute: &usd::Attribute) -> Option<bool> {
    attribute.get::<bool>().ok().flatten()
}

/// The composed value of `attribute` as a switch, or `None` where nothing is authored: a wire
/// into a prim that authors no such bool drives it as a number, on from one half.
fn switch_of(attribute: &usd::Attribute) -> Option<bool> {
    bool_of(attribute).or_else(|| number_of(attribute).map(|on| on >= 0.5))
}

/// The composed value of `attribute` as three numbers, authored as doubles or floats.
fn triple_of(attribute: &usd::Attribute) -> Option<[f64; 3]> {
    triple_at(attribute, None)
}

/// The value of `attribute` at `time` as three numbers, authored as doubles or floats; its
/// default value where `time` is `None`.
fn triple_at(attribute: &usd::Attribute, time: Option<usd::TimeCode>) -> Option<[f64; 3]> {
    if let Ok(Some(double)) = attribute.get_at::<gf::Vec3d>(time) {
        return Some([double.x, double.y, double.z]);
    }
    let float: gf::Vec3f = attribute.get_at(time).ok().flatten()?;
    Some([float.x, float.y, float.z].map(f64::from))
}

/// Everything a renderer draws of a stage.
#[derive(Debug, Clone, Default)]
pub struct SceneDrawing {
    /// Every mesh the stage shows, in the stage's prim order, then every mesh inside an instance,
    /// in the same order.
    pub meshes: Vec<DrawnMesh>,
    /// Every material a mesh is bound to; a mesh names one by its index here.
    pub materials: Vec<DrawnMaterial>,
    /// Every texture a material or a rect light reads; each names one by its index here.
    pub textures: Vec<DrawnTexture>,
    /// Every light the stage shows.
    pub lights: Vec<DrawnLight>,
    /// Every camera card the stage shows, in the stage's prim order.
    pub cards: Vec<DrawnCard>,
    /// Every camera background the stage holds, in the stage's prim order.
    pub backgrounds: Vec<DrawnBackground>,
    /// Every head occluder the stage shows, as the head-shaped body it hides what is behind with.
    pub occluders: Vec<DrawnMesh>,
    /// The live face each head occluder under a face anchor also hides what is behind with.
    pub faces: Vec<DrawnFace>,
    /// Every visible camera of the stage, in prim order; the face points are seen through the
    /// first.
    pub cameras: Vec<DrawnCamera>,
    /// Whether the stage holds a face anchor, which the first camera places.
    pub holds_a_face_anchor: bool,
    /// Which axis of the stage points up.
    pub up_axis: UpAxis,
    /// A number no other stage's geometry has, the same for each drawing of a stage while its
    /// meshes' points, blend shapes and skins stay the same, or `None` for a drawing made by
    /// hand.
    pub geometry_generation: Option<u64>,
    /// Every texture a material reads that could not be read or decoded, such as a missing
    /// file or a format other than PNG, JPEG, OpenEXR and Radiance HDR, with why; the inputs it
    /// feeds take their own values.
    pub unreadable_textures: Vec<UnreadableTexture>,
    /// The image the stage's first dome light with a readable one lights the scene from.
    pub environment: Option<DrawnEnvironment>,
    /// The prim of each object added to be drawn as many copies, such as an Instances node's
    /// shape: every mesh under one is drawn once for each copy, in a draw of its own, and in no
    /// other draw.
    pub instanced: Vec<String>,
    /// The meshes inside the stage's instances the drawing has no room for.
    pub left_out_of_instances: LeftOutOfInstances,
    /// The instance each mesh inside one is placed by, the outermost, by the mesh's path: the
    /// prim an edit moves, as what is inside an instance takes none.
    pub instance_of_mesh: HashMap<String, String>,
}

impl SceneDrawing {
    /// Which of `instanced` the mesh at `path` is under, by its index there; `None` for a mesh
    /// drawn once.
    pub fn instanced_object_of(&self, path: &str) -> Option<usize> {
        self.instanced
            .iter()
            .position(|prim| is_at_or_under(path, prim))
    }
}

/// Whether the prim at `path` is the one at `prim` or under it.
pub(crate) fn is_at_or_under(path: &str, prim: &str) -> bool {
    path.strip_prefix(prim)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// A dome light's image, which lights the scene from every direction.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawnEnvironment {
    /// The index in `lights` of the dome light it is of.
    pub light: usize,
    /// Its latitude-longitude image, decoded.
    pub texture: DrawnTexture,
}

/// One mesh, as triangles: three corners each, every corner with its own position, normal and
/// texture coordinates in the mesh's own space.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawnMesh {
    /// The mesh prim's path.
    pub path: String,
    /// Which part of the mesh prim it is: 0 for all of it or the faces none of its material
    /// subsets hold, and from 1 for those the first subset holds, in the order it holds them.
    pub part: usize,
    /// The transform the mesh composes to through its parents, which takes its corners into
    /// the stage's space.
    pub world: Mat4d,
    /// Each corner's position, three to a triangle, counter-clockwise seen from its front: the
    /// mesh's geometry, shared by every drawing of it, as are its normals, texture coordinates
    /// and corner points.
    pub positions: Arc<[[f32; 3]]>,
    /// Each corner's normal: the mesh's own, or its triangle's where it has none.
    pub normals: Arc<[[f32; 3]]>,
    /// Each corner's texture coordinates, `(0, 0)` at an image's bottom left; all zero where
    /// the mesh has none.
    pub texture_coordinates: Arc<[[f32; 2]]>,
    /// Each corner's coordinates in the second set its material names, all zero where the mesh has
    /// none of that name, or `None` where its material reads one set alone.
    pub second_texture_coordinates: Option<Arc<[[f32; 2]]>>,
    /// Each corner's tangent, the way its texture's `s` runs, with `w` saying which way `t`
    /// runs: the mesh's own `primvars:tangents`, or MikkTSpace's where it authors none.
    pub tangents: Arc<[[f32; 4]]>,
    /// The index in `SceneDrawing::materials` of the material the mesh is bound to, or `None`
    /// for one drawn in its display color.
    pub material: Option<usize>,
    /// The mesh's display color, white where it has none.
    pub display_color: [f32; 3],
    /// Whether both faces of each triangle are drawn.
    pub double_sided: bool,
    /// The index of the mesh's point each corner is at, which its blend shapes move.
    pub corner_points: Arc<[u32]>,
    /// The blend shapes the mesh binds, if it binds any.
    pub blend_shapes: Option<DrawnBlendShapes>,
    /// The skeleton's joints that move the mesh's points, if it is bound to one; its `world`
    /// is then the skeleton's.
    pub skin: Option<DrawnSkin>,
}

/// A camera card: a live video standing in the scene, which Scene Render is wired with.
///
/// It stands on its origin along the stage's up axis, `height` tall and as wide as its video
/// is for that height, facing its +Z in a Y-up stage and its -Y in a Z-up one.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawnCard {
    /// The card prim's path, which an element of Scene Render's `cards` names.
    pub path: String,
    /// The transform the card composes to through its parents.
    pub world: Mat4d,
    /// How tall it stands, in its own space's units.
    pub height: f32,
    /// How far toward its front the nearest part of its depth picture comes.
    pub relief: f32,
    /// Whether it casts a shadow onto the set from each light that casts one.
    pub cast_shadow: bool,
    /// How much of a light its shadow keeps from what lies behind it, from 0 to 1.
    pub shadow_strength: f32,
    /// What its video's linear light is multiplied by: its exposure, white balance and tint.
    pub video_gain: [f32; 3],
}

/// A Preview Surface material: each input as a value or a texture read.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawnMaterial {
    /// The material prim's path.
    pub path: String,
    /// The surface's base color.
    pub base_color: MaterialInput<[f32; 3]>,
    /// How opaque the surface is, 1 for fully.
    pub opacity: MaterialInput<f32>,
    /// The opacity below which a fragment is cut away, or 0 to blend instead.
    pub opacity_threshold: f32,
    /// What a blended surface's opacity fades: its diffuse light only, or all of it.
    pub opacity_mode: OpacityMode,
    /// How metallic the surface is, 0 to 1.
    pub metallic: MaterialInput<f32>,
    /// How rough the surface is, 0 to 1.
    pub roughness: MaterialInput<f32>,
    /// The light the surface gives off.
    pub emissive: MaterialInput<[f32; 3]>,
    /// The tangent-space normal map, read in -1..1 after its scale and bias, if it has one.
    pub normal: Option<TextureRead>,
    /// The ambient occlusion map, if it has one.
    pub occlusion: Option<TextureRead>,
    /// The height map read in the scene's units after its scale and bias, if it has one, which
    /// only a surface drawn through MaterialX shows. A height with no texture moves nothing.
    pub displacement: Option<TextureRead>,
    /// The primvar of a mesh its textures take their coordinates from, `st` unless it names
    /// another: its height map's, or its normal map's, where they name several.
    pub texture_coordinates_primvar: String,
    /// The primvar those of its textures that read another take theirs from, if any does.
    pub second_texture_coordinates_primvar: Option<String>,
    /// The specular workflow, clearcoat and index of refraction, which only MaterialX's own
    /// Preview Surface draws.
    pub specular: SpecularInputs,
    /// What the material draws through.
    pub shading: MaterialShading,
}

/// What a material draws through.
#[derive(Debug, Clone, PartialEq)]
pub enum MaterialShading {
    /// MaterialX's own `UsdPreviewSurface`, the material translated to it: a Preview Surface the
    /// stage authors with no `mtlx` render context, or what a mesh bound to no material draws as.
    PreviewSurfaceInMaterialX,
    /// MaterialX's own `gltf_pbr`, the material translated to it: one the layer a glTF file is
    /// read into writes, as a Preview Surface with what glTF's own model takes past it.
    GltfPbrInMaterialX(Box<GltfPbrInputs>),
    /// The MaterialX document the material's `mtlx` render context names; its Preview Surface's
    /// inputs are what the matte stand-in draws it with where that document's shader cannot be made.
    MaterialXDocument(Box<DrawnMaterialX>),
}

impl DrawnMaterial {
    /// The MaterialX document the material draws through, if its `mtlx` render context names one.
    pub fn materialx(&self) -> Option<&DrawnMaterialX> {
        match &self.shading {
            MaterialShading::MaterialXDocument(materialx) => Some(materialx),
            _ => None,
        }
    }

    /// Whether the material is translated to MaterialX's own `UsdPreviewSurface` or `gltf_pbr`.
    pub fn translated_to_materialx(&self) -> bool {
        matches!(
            self.shading,
            MaterialShading::PreviewSurfaceInMaterialX | MaterialShading::GltfPbrInMaterialX(_)
        )
    }

    /// What glTF's own model takes past the Preview Surface, for a glTF file's material.
    pub fn gltf_pbr(&self) -> Option<&GltfPbrInputs> {
        match &self.shading {
            MaterialShading::GltfPbrInMaterialX(inputs) => Some(inputs),
            _ => None,
        }
    }
}

/// What a glTF file's material holds past its Preview Surface.
#[derive(Debug, Clone, PartialEq)]
pub struct GltfPbrInputs {
    /// What the surface holds where it transmits light, and then its Preview Surface's opacity is
    /// the share of light that does not pass; otherwise that opacity is its alpha.
    pub transmitting: Option<GltfTransmission>,
    /// How strongly a dielectric reflects, 0 to 1.
    pub specular: MaterialInput<f32>,
    /// The color a dielectric reflects seen head on.
    pub specular_color: MaterialInput<[f32; 3]>,
    /// The color of the sheen of a cloth's fibers, black for none.
    pub sheen_color: MaterialInput<[f32; 3]>,
    /// How rough that sheen is, 0 to 1.
    pub sheen_roughness: MaterialInput<f32>,
    /// The clearcoat's tangent-space normal map, read in -1..1 after its scale and bias.
    pub clearcoat_normal: Option<TextureRead>,
}

/// What a glTF file's material that transmits light holds beside how much.
#[derive(Debug, Clone, PartialEq)]
pub struct GltfTransmission {
    /// How much of the surface there is, 0 to 1, its reflection included.
    pub alpha: MaterialInput<f32>,
    /// The alpha below which the surface is cut away, or 0 to blend it.
    pub alpha_cutoff: f32,
    /// How thick the volume the surface bounds is, or 0 for a thin sheet, which bends no light.
    pub thickness: MaterialInput<f32>,
}

/// A Preview Surface's specular workflow, clearcoat and index of refraction, each the
/// specification's fallback where the surface authors none.
#[derive(Debug, Clone, PartialEq)]
pub struct SpecularInputs {
    /// Whether the surface's reflection is colored by `specular_color` rather than by its
    /// metallic input.
    pub use_specular_workflow: bool,
    /// The reflection's color seen head on, in the specular workflow.
    pub specular_color: MaterialInput<[f32; 3]>,
    /// How strong a second, clear reflection over the surface is, 0 to 1.
    pub clearcoat: MaterialInput<f32>,
    /// How rough that clear reflection is, 0 to 1.
    pub clearcoat_roughness: MaterialInput<f32>,
    /// The index of refraction a dielectric surface reflects by.
    pub ior: MaterialInput<f32>,
}

/// What a blended Preview Surface's opacity fades, as its `inputs:opacityMode` says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OpacityMode {
    /// The diffuse light only: the reflection and the light it gives off stay whole, as clear
    /// glass still reflects. The Preview Surface's fallback.
    #[default]
    Transparent,
    /// All of its light, so a surface of opacity 0 is not seen at all.
    Presence,
}

impl OpacityMode {
    /// The mode as `inputs:opacityMode` names it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Transparent => "transparent",
            Self::Presence => "presence",
        }
    }
}

/// A material input: a value, or a texture read through its scale and bias.
#[derive(Debug, Clone, PartialEq)]
pub enum MaterialInput<T> {
    Value(T),
    Texture(TextureRead),
}

/// One read of a texture: which texture, which of its channels the input takes, and the scale
/// and bias each RGBA channel goes through, `value * scale + bias`.
#[derive(Debug, Clone, PartialEq)]
pub struct TextureRead {
    /// The index of the texture in `SceneDrawing::textures`.
    pub texture: usize,
    /// The channel, or channels, the input takes.
    pub channel: TextureChannel,
    pub scale: [f32; 4],
    pub bias: [f32; 4],
    /// Whether the texture's colors are sRGB, to be made linear before the scale and bias.
    pub srgb: bool,
    /// How the texture repeats past its edges across and down.
    pub wrap: [TextureWrap; 2],
    /// Where on the surface it is read.
    pub coordinates: TextureCoordinatesRead,
}

/// How a texture is read past its edges, as `UsdUVTexture`'s `wrapS` and `wrapT` say.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextureWrap {
    /// Over again from the other edge, as USD reads one that names none.
    #[default]
    Repeat,
    /// The edge's texel.
    Clamp,
    /// Over again, flipped each time.
    Mirror,
    /// Black.
    Black,
}

impl TextureWrap {
    /// How the texture repeats, in a word: `repeat`, `clamp`, `mirror` or `black`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Repeat => "repeat",
            Self::Clamp => "clamp",
            Self::Mirror => "mirror",
            Self::Black => "black",
        }
    }
}

/// The axis of a stage that points up, as its `upAxis` says: Y unless it names Z.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UpAxis {
    #[default]
    Y,
    Z,
}

/// The channels of a texture an input takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextureChannel {
    Rgb,
    R,
    G,
    B,
    A,
}

impl TextureChannel {
    /// The channel as `UsdUVTexture` names its output: `rgb`, `r`, `g`, `b` or `a`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rgb => "rgb",
            Self::R => "r",
            Self::G => "g",
            Self::B => "b",
            Self::A => "a",
        }
    }

    /// Which of a texel's four numbers the channel is, the first of all three colors'.
    pub(crate) fn index(self) -> usize {
        match self {
            Self::Rgb | Self::R => 0,
            Self::G => 1,
            Self::B => 2,
            Self::A => 3,
        }
    }
}

/// One texture's pixels, row by row from the image's top.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawnTexture {
    /// Where the texture was read from.
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub texels: TextureTexels,
    /// Whether every texel's alpha is 1.
    pub is_opaque: bool,
}

/// A texture's RGBA pixels, shared, so a drawing made again from the same decoded texture does
/// not copy them.
#[derive(Debug, Clone, PartialEq)]
pub enum TextureTexels {
    /// Eight bits a channel, as a PNG or JPEG decodes.
    Rgba8(Arc<[u8]>),
    /// A 16-bit float a channel, as the bits of an IEEE half, as an OpenEXR or Radiance HDR
    /// image decodes: linear, with values above 1 kept.
    Rgba16Float(Arc<[u16]>),
}

impl TextureTexels {
    /// The eight-bit channels, or `None` for float texels.
    pub fn as_rgba8(&self) -> Option<&[u8]> {
        match self {
            Self::Rgba8(rgba) => Some(rgba),
            Self::Rgba16Float(_) => None,
        }
    }

    /// Whether every texel's alpha is 1.
    pub(super) fn are_opaque(&self) -> bool {
        const OPAQUE_HALF: u16 = half::f16::ONE.to_bits();
        match self {
            Self::Rgba8(rgba) => rgba
                .as_chunks::<4>()
                .0
                .iter()
                .all(|texel| texel[3] == u8::MAX),
            Self::Rgba16Float(rgba) => rgba
                .as_chunks::<4>()
                .0
                .iter()
                .all(|texel| texel[3] == OPAQUE_HALF),
        }
    }

    /// The least and the greatest the texels' `channel` may hold: 0 to 1 for eight-bit texels, and
    /// for floats 0 or what they do hold past it, whichever is farther.
    pub(crate) fn range_of(&self, channel: TextureChannel) -> [f32; 2] {
        // The bits of a half are its sign, then its size in the order of the sizes.
        const SIGN: u16 = 0x8000;
        let Self::Rgba16Float(halves) = self else {
            return [0.0, 1.0];
        };
        let (below, above) =
            halves
                .iter()
                .skip(channel.index())
                .step_by(4)
                .fold((0, 0), |(below, above), &bits| {
                    let size = (bits & !SIGN).min(half::f16::MAX.to_bits());
                    if bits & SIGN == 0 {
                        (below, size.max(above))
                    } else {
                        (size.max(below), above)
                    }
                });
        [
            -half::f16::from_bits(below).to_f32(),
            half::f16::from_bits(above).to_f32(),
        ]
    }

    /// The mean of the texels' `channel`, its first where it is several, 0 to 1 for eight-bit
    /// texels, each made linear first where `srgb` says they are sRGB; `None` for a texture with
    /// none. Floats are linear already.
    pub fn mean_of(&self, channel: TextureChannel, srgb: bool) -> Option<f32> {
        let at = match channel {
            TextureChannel::Rgb | TextureChannel::R => 0,
            TextureChannel::G => 1,
            TextureChannel::B => 2,
            TextureChannel::A => 3,
        };
        let (sum, count) = match self {
            Self::Rgba8(rgba) => {
                rgba.as_chunks::<4>()
                    .0
                    .iter()
                    .fold((0.0, 0_u64), |(sum, count), texel| {
                        let held = f64::from(texel[at]) / 255.0;
                        (
                            sum + if srgb { linear_of_srgb(held) } else { held },
                            count + 1,
                        )
                    })
            }
            Self::Rgba16Float(rgba) => rgba
                .as_chunks::<4>()
                .0
                .iter()
                .fold((0.0, 0_u64), |(sum, count), texel| {
                    (sum + half::f16::from_bits(texel[at]).to_f64(), count + 1)
                }),
        };
        (count > 0).then(|| (sum / count as f64) as f32)
    }

    /// Whether the texels are floats, which are linear whatever their file.
    pub fn is_float(&self) -> bool {
        matches!(self, Self::Rgba16Float(_))
    }

    /// The texture format the texels are uploaded into: `rgba8_unorm`, or `rgba16_float` for
    /// floats.
    pub fn format_name(&self) -> &'static str {
        match self {
            Self::Rgba8(_) => "rgba8_unorm",
            Self::Rgba16Float(_) => "rgba16_float",
        }
    }
}

/// The linear value of an sRGB `held`, both 0 to 1.
fn linear_of_srgb(held: f64) -> f64 {
    if held <= 0.04045 {
        held / 12.92
    } else {
        ((held + 0.055) / 1.055).powf(2.4)
    }
}

/// A texture a material reads that could not be read or decoded.
#[derive(Debug, Clone, PartialEq)]
pub struct UnreadableTexture {
    /// Where the texture was to be read from.
    pub path: String,
    /// Why it could not be: the file could not be read, or its bytes could not be decoded.
    pub reason: String,
}

/// Every texture a stage has decoded, by the path it was read from, or why it could not be read
/// or decoded, so drawing the stage again after an edit decodes nothing again.
#[derive(Debug, Default)]
pub struct DecodedTextures {
    pub(crate) by_path: HashMap<String, Result<DrawnTexture, String>>,
}

/// A light, by its schema.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DrawnLightKind {
    /// Light from far away along the light's -Z, as the sun's, from a disk seen `angle_degrees`
    /// wide.
    Distant { angle_degrees: f32 },
    /// Light from a point, or a sphere whose radius in the world is `radius`, at the light's origin.
    Sphere { radius: f32 },
    /// Light from a rectangle facing the light's -Z, its sides as the light's transform finds them.
    Rect { width: f32, height: f32 },
    /// Light from a disk facing the light's -Z, its radius as the light's transform finds it.
    Disk { radius: f32 },
    /// Light from every direction, as a sky's; its image's top pole along its own +Z where
    /// `pole_is_z`, along its +Y otherwise.
    Dome { pole_is_z: bool },
}

/// One light: its kind, where it is and which way it faces, and how bright and what color it
/// is.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawnLight {
    /// The light prim's path.
    pub path: String,
    pub kind: DrawnLightKind,
    /// The transform the light composes to; it faces its -Z.
    pub world: Mat4d,
    pub color: [f32; 3],
    /// How bright it is: its intensity scaled by two to the power of its exposure, as the
    /// radiance a rect or disk light sends from its face, divided by its area in the world where it
    /// normalizes its power, as what a distant light lights a surface facing it by, its radiance
    /// over its disk where it does not normalize, and as how much a sphere light shines in each
    /// direction, the radiance times
    /// the disk it shows, which is a quarter of its intensity where it normalizes or is a point.
    pub intensity: f32,
    /// The half angle of the cone a spot light shines in, in degrees, if it shapes one.
    pub cone_angle_degrees: Option<f32>,
    /// How far in from its cone's edge a spot light fades in, as a share of the cone: 0 for a
    /// hard edge.
    pub cone_softness: f32,
    /// Whether what stands in its way keeps its light from what lies behind.
    pub casts_shadow: bool,
    /// How soft its shadow's edges are, as a multiple of how soft its size makes them: 1 as its
    /// size does, 0 for hard ones.
    pub shadow_softness: f32,
    /// How much of its light a surface mirrors to the eye, beside what it scatters of it: 1 for all.
    pub mirrored: f32,
    /// The index in `textures` of the image a rect light shows across its face, if it names one
    /// that can be read.
    pub texture: Option<usize>,
}

/// A camera a renderer may look through: where it is, which way it looks (its -Z) and its lens.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawnCamera {
    /// The camera prim's path.
    pub path: String,
    pub world: Mat4d,
    pub orthographic: bool,
    /// The lens's focal length, in tenths of a scene unit, as its apertures.
    pub focal_length: f32,
    pub horizontal_aperture: f32,
    pub vertical_aperture: f32,
    /// The nearest and farthest distances it draws.
    pub clipping_range: [f32; 2],
    /// The focal length over how wide the lens's opening is; 0 for a lens that focuses everything.
    pub f_stop: f32,
    /// How far from the camera what is in focus is, in scene units.
    pub focus_distance: f32,
}

/// The axis `stage`'s `upAxis` names, Y for one that names none.
fn up_axis_of(stage: &usd::Stage) -> UpAxis {
    let up_axis = stage
        .stage_metadata("upAxis")
        .ok()
        .flatten()
        .and_then(|value| openusd::tf::Token::try_from(value).ok());
    match up_axis.as_ref().map(openusd::tf::Token::as_str) {
        Some("Z") => UpAxis::Z,
        _ => UpAxis::Y,
    }
}

/// The prim types a drawing holds something of, beside those drawn as a mesh.
pub(crate) const DRAWN_TYPES: &[&str] = &[
    "CameraCard",
    "CameraBackground",
    "HeadOccluder",
    "Camera",
    "DistantLight",
    "SphereLight",
    "RectLight",
    "DiskLight",
    "DomeLight",
];

/// Each mesh's geometry, read once while the stage's geometry stays the same: its triangles, by
/// the mesh's path, or its prototype's for one inside an instance, and what its corners take from
/// its material, and its blend shapes' and skin's, by its path. A drawing then only places, weighs
/// and poses them.
#[derive(Debug, Default)]
pub struct BoundGeometry {
    /// The stage's geometry generation the meshes' were read at.
    generation: u64,
    /// The parts each mesh is drawn in, by its path, or its prototype's for one inside an
    /// instance.
    parts: HashMap<String, Arc<MeshParts>>,
    /// The triangles of each part of each mesh, `None` for one with no faces.
    triangles: HashMap<(String, CornersReadFor), Vec<Option<MeshTriangles>>>,
    /// The keys of `triangles` under a placed normal map the drawing being made has read. It lets go
    /// of the others, so a normal map turned every frame leaves no triangles behind.
    read_under_placed_normal_maps: HashSet<(String, CornersReadFor)>,
    meshes: HashMap<String, (Option<DrawnBlendShapes>, Option<DrawnSkin>)>,
    /// How many deformation texels each mesh inside an instance a drawing left out takes, by its
    /// path, so one with no room for them reads no blend shapes or skin again to leave it out.
    deformation_texels_of_each_left_out: HashMap<String, usize>,
}

/// A mesh's triangles as `DrawnMesh` holds them, with what else of the mesh's own attributes a
/// drawing takes: its display color, whether it is double sided, and how many points it has.
#[derive(Debug, Clone)]
struct MeshTriangles {
    positions: Arc<[[f32; 3]]>,
    normals: Arc<[[f32; 3]]>,
    texture_coordinates: Arc<[[f32; 2]]>,
    second_texture_coordinates: Option<Arc<[[f32; 2]]>>,
    tangents: Arc<[[f32; 4]]>,
    corner_points: Arc<[u32]>,
    display_color: [f32; 3],
    double_sided: bool,
    point_count: usize,
}

/// Read what a renderer draws of `stage`: every defined, active and visible mesh and USD shape, the
/// materials and textures they read, the lights, the camera cards, camera backgrounds and head
/// occluders, and the cameras. Each texture is decoded once into
/// `decoded` and taken from it after, and each mesh's blend shapes and skin are read once into
/// `bound` while the stage's geometry stays at `geometry_generation`, a number no other stage's
/// geometry has. The meshes inside instances past `most_triangles` in all are left out.
pub(crate) fn drawing_of_the_stage(
    stage: &usd::Stage,
    decoded: &mut DecodedTextures,
    bound: &mut BoundGeometry,
    geometry_generation: u64,
    most_triangles: usize,
) -> Result<SceneDrawing, SceneRefusal> {
    if bound.generation != geometry_generation {
        bound.generation = geometry_generation;
        bound.parts.clear();
        bound.triangles.clear();
        bound.meshes.clear();
        bound.deformation_texels_of_each_left_out.clear();
    }
    bound.read_under_placed_normal_maps.clear();
    let mut paths = Vec::new();
    stage
        .traverse(usd::PrimPredicate::DEFAULT_PROXIES, |path| {
            paths.push(path.clone())
        })
        .map_err(SceneRefusal::stage)?;
    let mut drawing = SceneDrawing {
        up_axis: up_axis_of(stage),
        geometry_generation: Some(geometry_generation),
        ..SceneDrawing::default()
    };
    let mut materials = MaterialsDrawn::default();
    let mut in_instances = Vec::new();
    for path in paths {
        let prim = stage.prim(path.clone()).map_err(SceneRefusal::stage)?;
        let type_name = prim
            .type_name()
            .map_err(SceneRefusal::stage)?
            .map(|token| token.as_str().to_owned())
            .unwrap_or_default();
        drawing.holds_a_face_anchor |= type_name == FACE_ANCHOR;
        // A prim of a type nothing draws, such as a character's many blend shapes, is passed
        // over before its visibility is looked up through every prim above it.
        let is_drawn = is_drawn_as_a_mesh(&type_name) || DRAWN_TYPES.contains(&type_name.as_str());
        if !is_drawn || drawn_meshes::is_invisible(stage, &path)? {
            continue;
        }
        match type_name.as_str() {
            mesh if is_drawn_as_a_mesh(mesh) => {
                let shared = meshes_in_instances::shared_path(&prim)?;
                if shared != path.as_str() {
                    in_instances.push((prim, shared));
                } else {
                    let parts = drawn_parts_with_their_materials(
                        stage,
                        &prim,
                        &mut drawing,
                        &mut materials,
                        decoded,
                        bound,
                    )?;
                    drawing.meshes.extend(parts);
                }
            }
            "CameraCard" => drawing.cards.push(camera_cards::drawn_card(stage, &prim)?),
            "CameraBackground" => drawing.backgrounds.push(DrawnBackground {
                path: path.to_string(),
            }),
            "HeadOccluder" => {
                let anchor = face_filter::face_anchor_over(stage, &path)?;
                drawing.occluders.push(face_filter::drawn_head_occluder(
                    stage,
                    &prim,
                    anchor.as_ref(),
                )?);
                if let Some(anchor) = &anchor {
                    drawing
                        .faces
                        .push(face_filter::drawn_face(stage, &prim, anchor)?);
                }
            }
            // One inside an instance is drawn wherever that is, and has no place of its own.
            "Camera" if meshes_in_instances::shared_path(&prim)? == path.as_str() => {
                drawing
                    .cameras
                    .push(lights_and_camera::drawn_camera(stage, &prim)?);
            }
            light_type => {
                if let Some(mut light) = lights_and_camera::drawn_light(stage, &prim, light_type)? {
                    if matches!(light.kind, DrawnLightKind::Rect { .. })
                        && let Some(resolved) = lights_and_camera::rect_light_image(&prim)
                    {
                        light.texture = drawn_materials::texture_index(
                            &resolved,
                            &mut drawing.textures,
                            &mut materials.textures_by_path,
                            decoded,
                            &mut drawing.unreadable_textures,
                        );
                    }
                    if drawing.environment.is_none()
                        && matches!(light.kind, DrawnLightKind::Dome { .. })
                    {
                        drawing.environment = lights_and_camera::dome_image(
                            &prim,
                            decoded,
                            &mut drawing.unreadable_textures,
                        )
                        .map(|texture| DrawnEnvironment {
                            light: drawing.lights.len(),
                            texture,
                        });
                    }
                    drawing.lights.push(light);
                }
            }
        }
    }
    meshes_in_instances::draw_the_meshes_in_instances(
        stage,
        in_instances,
        &mut drawing,
        &mut materials,
        decoded,
        bound,
        most_triangles,
    )?;
    bound.let_go_of_normal_maps_turned_away();
    Ok(drawing)
}

/// The materials and textures a drawing has so far, by where each is read from.
#[derive(Debug, Default)]
struct MaterialsDrawn {
    /// The index of each material in the drawing, `None` for one with nothing to draw: by its
    /// path, or its prototype's for one inside an instance, which every instance shares.
    materials_by_path: HashMap<String, Option<usize>>,
    /// The index of each texture in the drawing.
    textures_by_path: HashMap<String, usize>,
}

impl MaterialsDrawn {
    /// Forget each material and texture the drawing no longer holds, keeping its first
    /// `materials` and `textures`.
    fn forget_those_past(&mut self, materials: usize, textures: usize) {
        self.materials_by_path
            .retain(|_, index| index.is_none_or(|index| index < materials));
        self.textures_by_path.retain(|_, index| *index < textures);
    }
}

/// The triangles of the mesh `prim`, a drawn mesh for each part of it a material subset binds a
/// material to and one for the rest, each with its material; none for a mesh with no faces.
fn drawn_parts_with_their_materials(
    stage: &usd::Stage,
    prim: &usd::Prim,
    drawing: &mut SceneDrawing,
    materials: &mut MaterialsDrawn,
    decoded: &mut DecodedTextures,
    bound: &mut BoundGeometry,
) -> Result<Vec<DrawnMesh>, SceneRefusal> {
    let parts = mesh_parts::parts_of(prim, &mut bound.parts)?;
    let mut drawn = Vec::new();
    for part in parts.drawn() {
        let bound_at = parts.bound_at(stage, prim.path(), part)?;
        let material = material_index(stage, &bound_at, drawing, materials, decoded)?;
        let read_for = CornersReadFor::of(material.and_then(|index| drawing.materials.get(index)));
        let mesh = drawn_meshes::drawn_mesh(stage, prim, &parts, part, read_for, bound)?;
        drawn.extend(mesh.map(|mesh| DrawnMesh { material, ..mesh }));
    }
    Ok(drawn)
}

/// The index in `drawing` of the material bound at the prim at `path`, which `drawing` takes
/// where it does not hold it yet, or `None` where none is bound or it has nothing to draw.
fn material_index(
    stage: &usd::Stage,
    path: &sdf::Path,
    drawing: &mut SceneDrawing,
    materials: &mut MaterialsDrawn,
    decoded: &mut DecodedTextures,
) -> Result<Option<usize>, SceneRefusal> {
    let Some(material_path) = drawn_materials::bound_material_path(stage, path)? else {
        return Ok(None);
    };
    let material_prim = stage
        .prim(material_path.as_str())
        .map_err(SceneRefusal::stage)?;
    let shared = meshes_in_instances::shared_path(&material_prim)?;
    if let Some(index) = materials.materials_by_path.get(&shared) {
        return Ok(*index);
    }
    let index = drawn_materials::drawn_material(
        stage,
        &material_path,
        &mut drawing.textures,
        &mut materials.textures_by_path,
        decoded,
        &mut drawing.unreadable_textures,
    )?
    .map(|material| {
        drawing.materials.push(material);
        drawing.materials.len() - 1
    });
    materials.materials_by_path.insert(shared, index);
    Ok(index)
}
