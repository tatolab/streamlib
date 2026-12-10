// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A stage's drawing laid out as the vertices and textures a Scene Render node's shaders read,
//! so a whole scene draws in one draw call whatever it holds:
//!
//! - the vertices, `FLOATS_PER_CORNER` floats a corner: its position and the index of its mesh,
//!   its normal, its texture coordinates, the normal of its triangle in its mesh's space, the
//!   faces of its triangle that are drawn, the index of the mesh's point it is at, and its
//!   tangent;
//! - the records texture, RGBA float texels holding each mesh's transforms, material index,
//!   camera card or background number, display colour and kind and where its blend shapes
//!   and joints are, then each material's inputs, then each light, then each mesh's blend
//!   shape weights, four to a texel, then each skinned mesh's joint transforms;
//! - the deformations texture, each blend shape's offset of each point of its mesh and of
//!   that point's normal, two texels a point, then each skinned mesh's joints and weights of
//!   each point, two texels a point, which changes only when the meshes do;
//! - the images, every texture a material or a light reads, each its own GPU texture at its own
//!   resolution, read by its index in `images`, which the records name.
//!
//! A texel at index `i` of a float texture sits at column `i % DATA_TEXTURE_WIDTH`, row
//! `i / DATA_TEXTURE_WIDTH`.

mod drawing_view;
mod environment;
mod face_grid;
mod laid_out_vertices;
mod light_records;
mod materialx_corners;

pub use materialx_corners::MaterialXCorners;
use materialx_corners::note_the_materialx_corners;

use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use openusd::gf::{Mat4d, Range3d};

pub use drawing_view::{DrawingView, ViewCamera, drawing_view, editor_drawing_view};
pub use environment::LaidOutEnvironment;
use environment::laid_out_environment;
pub use face_grid::FACE_GRID_CELLS;
use face_grid::{CORNERS_PER_FACE, FaceProjection, face_grid_count, face_grids};
use laid_out_vertices::GridCorners;
pub use laid_out_vertices::Vertices;
pub use light_records::TEXELS_PER_LIGHT;

use crate::scene_drawing::{
    DrawnBackground, DrawnCamera, DrawnCard, DrawnMesh, DrawnTexture, MaterialInput, OpacityMode,
    SceneDrawing, TextureChannel, TextureRead, TextureWrap, UpAxis,
};
use crate::scene_refusal::SceneRefusal;

/// How many texels wide each float texture is.
pub const DATA_TEXTURE_WIDTH: usize = 4096;

/// The tangent of a flat grid's corners: a background's, a card's or a face's, whose texture's
/// `s` runs along its own +X and `t` along its normal crossed with that.
pub(crate) const FLAT_GRID_TANGENT: [f32; 4] = [1.0, 0.0, 0.0, 1.0];

/// `corners` corners' tangents of a flat grid.
fn flat_grid_tangents(corners: usize) -> Arc<[[f32; 4]]> {
    vec![FLAT_GRID_TANGENT; corners].into()
}

/// How many floats a corner takes in the vertices: its position and its mesh's index, its
/// normal, its texture coordinates, its triangle's normal, the faces of its triangle that are
/// drawn, the index of its mesh's point it is at, and its tangent with which way its `t` runs.
pub const FLOATS_PER_CORNER: usize = 18;
/// Where in a corner's floats the faces of its triangle that are drawn are.
pub const FACES_OFFSET: usize = 12;

/// A corner's faces drawn: those its mesh's sides say.
pub const FACES_OF_THE_MESH: f32 = 0.0;
/// A corner's faces drawn: only a face turned away from the eye.
pub const FACES_TURNED_AWAY: f32 = 1.0;
/// A corner's faces drawn: only a face turned toward the eye.
pub const FACES_TURNED_TOWARD: f32 = 2.0;

/// The most triangles a Scene Render draws, so its vertices stay under 300 MB.
pub const MOST_TRIANGLES: usize = 2_000_000;

/// How many texels a mesh takes in the records texture: four rows of its transform, three of
/// the transform its normals take, its material, its display colour, its blend shapes: their
/// first texel in the deformations texture, the mesh's point count, how many it has and the
/// first texel of their weights in the records texture; and its skin: the first texel of its
/// points' joints in the deformations texture, how many joints it has and the first texel of
/// their transforms in the records texture.
pub const TEXELS_PER_MESH: usize = 11;

/// How many texels one point of one blend shape takes in the deformations texture: its offset,
/// then its normal's.
pub const TEXELS_PER_BLEND_SHAPE_POINT: usize = 2;

/// How many blend shape weights one texel of the records texture holds.
pub const WEIGHTS_PER_TEXEL: usize = 4;

/// How many texels one point of a skinned mesh takes in the deformations texture: the indices
/// of the joints that move it, then how much each does.
pub const TEXELS_PER_SKINNED_POINT: usize = 2;

/// How many texels one joint of a skinned mesh takes in the records texture: the first three
/// columns of its transform, which multiplies a row.
pub const TEXELS_PER_JOINT: usize = 3;

/// The most texels the deformations texture holds: every one of them is named by a 32-bit
/// float, which counts whole numbers exactly up to here.
pub const MOST_DEFORMATION_TEXELS: usize = 1 << 24;

/// How many texels one material input takes: its value, then the index of its texture in
/// `images`, the texture's scale, its bias, and how it is read.
pub const TEXELS_PER_MATERIAL_INPUT: usize = 5;

/// The most images the shaders read: the length of the array of textures they declare. An image
/// past it is read as white, as an image that cannot be read is.
pub const MOST_IMAGES: usize = 256;

/// The material inputs, in the order a material record holds them.
pub const MATERIAL_INPUTS: usize = 7;

/// How many texels a material takes in the records texture: its opacity threshold, then each
/// input.
pub const TEXELS_PER_MATERIAL: usize = 1 + MATERIAL_INPUTS * TEXELS_PER_MATERIAL_INPUT;

/// The most rows a float texture may have: the longest side every GPU the runtime draws on
/// takes, so a scene with more records than fit is refused rather than failing on the GPU.
pub const LONGEST_DATA_TEXTURE: usize = 8192;

/// One RGBA float texel.
type Texel = [f32; 4];

/// A float texture's texels, padded to whole rows.
#[derive(Debug, Clone, PartialEq)]
pub struct FloatTexture {
    /// Its texels, `DATA_TEXTURE_WIDTH` to a row, four floats each.
    pub texels: Vec<f32>,
    /// How many rows it has, at least one.
    pub rows: usize,
}

impl FloatTexture {
    fn of(texels: &[Texel]) -> Self {
        let rows = texels.len().div_ceil(DATA_TEXTURE_WIDTH).max(1);
        let mut floats = Vec::with_capacity(rows * DATA_TEXTURE_WIDTH * 4);
        floats.extend(texels.iter().flatten());
        floats.resize(rows * DATA_TEXTURE_WIDTH * 4, 0.0);
        Self {
            texels: floats,
            rows,
        }
    }
}

/// The deformations texture: every blend shape's offsets and every skinned point's joints and
/// weights, with a number no other one has, the same as the drawing before's when it holds the
/// same, so a reader that uploaded that one need not upload it again.
#[derive(Debug, Clone, PartialEq)]
pub struct Deformations {
    pub texture: FloatTexture,
    pub generation: u64,
    /// The geometry generation of the stage it was laid out from, which a drawing of the same
    /// generation keeps it for without laying it out again.
    geometry_generation: Option<u64>,
}

/// How many deformations textures have been laid out, which numbers the next.
static DEFORMATIONS_LAID_OUT: AtomicU64 = AtomicU64::new(0);

impl Deformations {
    /// `texels`, laid out from a stage's geometry at `geometry_generation`, as a deformations
    /// texture: `earlier` when it holds them.
    fn of_or_kept(
        texels: &[Texel],
        geometry_generation: Option<u64>,
        earlier: Option<Arc<Self>>,
    ) -> Arc<Self> {
        let texture = FloatTexture::of(texels);
        match earlier {
            Some(earlier) if earlier.texture == texture => earlier,
            _ => Arc::new(Self {
                texture,
                generation: DEFORMATIONS_LAID_OUT.fetch_add(1, Ordering::Relaxed),
                geometry_generation,
            }),
        }
    }
}

/// Whether `mesh`'s material blends a partly transparent surface over what is behind it: one
/// with no opacity threshold whose opacity is under 1 or read from a texture. A mesh drawn as
/// copies is drawn in its own draw, in the order it is laid out, so it is never laid out as one.
fn is_see_through(drawing: &SceneDrawing, mesh: &DrawnMesh) -> bool {
    drawing.instanced_object_of(&mesh.path).is_none()
        && mesh
            .material
            .and_then(|index| drawing.materials.get(index))
            .is_some_and(|material| {
                material.opacity_threshold <= 0.0
                    && match material.opacity {
                        MaterialInput::Value(opacity) => opacity < 1.0,
                        MaterialInput::Texture(_) => true,
                    }
            })
}

/// How many texels `drawing`'s meshes' blend shapes and skins take in the deformations
/// texture.
fn deformation_texel_count(drawing: &SceneDrawing) -> usize {
    drawing
        .meshes
        .iter()
        .map(|mesh| {
            mesh.blend_shapes.as_ref().map_or(0, |shapes| {
                shapes.offsets.len() * TEXELS_PER_BLEND_SHAPE_POINT
            }) + mesh.skin.as_ref().map_or(0, |skin| {
                skin.joint_indices.len() * TEXELS_PER_SKINNED_POINT
            })
        })
        .sum()
}

/// How many texels `drawing`'s meshes' blend shape weights and joint transforms take in the
/// records texture.
fn weight_and_joint_texel_count(drawing: &SceneDrawing) -> usize {
    drawing
        .meshes
        .iter()
        .map(|mesh| {
            mesh.blend_shapes
                .as_ref()
                .map_or(0, |shapes| shapes.weights.len().div_ceil(WEIGHTS_PER_TEXEL))
                + mesh
                    .skin
                    .as_ref()
                    .map_or(0, |skin| skin.joint_transforms.len() * TEXELS_PER_JOINT)
        })
        .sum()
}

/// The corners of one see-through mesh, which the drawing lays out after everything else, and
/// where it stands, so a view can draw the see-through meshes from the farthest to the nearest.
#[derive(Debug, Clone, PartialEq)]
pub struct SeeThroughCorners {
    pub first_corner: usize,
    /// For a double-sided mesh, its faces turned away from the eye, then its faces turned
    /// toward it, each triangle twice.
    pub corner_count: usize,
    /// The middle of the box its corners fill, in the stage's space.
    pub middle: [f64; 3],
}

/// A stage's drawing as the vertices and textures the Scene Render node's shaders read.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawingTextures {
    /// Every corner's floats, shared with the drawing before it when that drew the same grids
    /// of the same geometry.
    pub vertices: Arc<Vertices>,
    /// How many corners the vertices hold.
    pub corner_count: usize,
    pub records: FloatTexture,
    /// Every blend shape's offsets and every skinned point's joints and weights, shared with the
    /// drawing before it when that held the same.
    pub deformations: Arc<Deformations>,
    /// The index of the first material's first texel in the records texture.
    pub first_material_texel: usize,
    /// The index of the first light's first texel in the records texture.
    pub first_light_texel: usize,
    /// How many lights the records texture holds.
    pub light_count: usize,
    /// Every texture a material or a light reads, by the index its records name, each uploaded
    /// at its own resolution; its texels are shared with the stage's decoded textures.
    pub images: Vec<DrawnTexture>,
    /// The box the meshes fill in the stage's space, or `None` for a stage with no meshes.
    pub bounds: Option<Range3d>,
    /// The camera the stage holds, which the view looks through, if it holds one.
    pub camera: Option<DrawnCamera>,
    pub up_axis: UpAxis,
    /// The prim path of every mesh by the index its corners name, as an editor names the one a
    /// pick pass drew; a camera card and its shadow name the card.
    pub mesh_paths: Vec<String>,
    /// The prim path of every camera card, then every camera background, by its number less one,
    /// as its mesh record names it.
    pub card_paths: Vec<String>,
    /// The corners of each see-through mesh, in stage order, the last corners of the vertices.
    pub see_through: Vec<SeeThroughCorners>,
    /// The corners of every card shadow's caster, laid out together; empty where no card casts.
    pub card_shadow_casters: Range<usize>,
    /// Each instanced object's prim and the corners of its meshes, laid out together, in the
    /// order the drawing names them; empty corners for one with no mesh.
    pub instanced: Vec<(String, Range<usize>)>,
    /// The image a dome light lights the scene from, if one has a readable image.
    pub environment: Option<LaidOutEnvironment>,
    /// Each material drawn through MaterialX and the corners of the meshes bound to it, in the
    /// order the materials are listed.
    pub materialx_corners: Vec<MaterialXCorners>,
}

/// What a drawing may keep of the one laid out before it: its deformations and vertices, each
/// kept where it holds what the drawing would lay out.
#[derive(Debug, Clone, Default)]
pub struct EarlierLayout {
    pub deformations: Option<Arc<Deformations>>,
    pub vertices: Option<Arc<Vertices>>,
}

impl DrawingTextures {
    /// What the drawing after this one may keep of it.
    pub fn earlier_layout(&self) -> EarlierLayout {
        EarlierLayout {
            deformations: Some(Arc::clone(&self.deformations)),
            vertices: Some(Arc::clone(&self.vertices)),
        }
    }
}

/// A shader flag: 1 when `on`, 0 when not.
fn flag(on: bool) -> f32 {
    f32::from(u8::from(on))
}

/// The transform a mesh's normals take under `world`: the inverse transpose of its rotation
/// and scale, as rows, so a normal `n` lands at `n * N` as a point does.
fn normal_transform(world: &Mat4d) -> [[f64; 3]; 3] {
    let inverse = world.inverse().unwrap_or(Mat4d::IDENTITY);
    // Row `r` of the transpose of the inverse is column `r` of the inverse.
    std::array::from_fn(|row| std::array::from_fn(|column| inverse[(column, row)]))
}

/// A material input's value texel, its fourth float saying whether a texture feeds it, and
/// the texture read that feeds it, if one does.
fn input_texel<T: Copy>(
    input: &MaterialInput<T>,
    as_rgb: impl Fn(T) -> [f32; 3],
) -> (Texel, Option<&TextureRead>) {
    match input {
        MaterialInput::Value(value) => {
            let [r, g, b] = as_rgb(*value);
            ([r, g, b, 0.0], None)
        }
        MaterialInput::Texture(read) => ([0.0, 0.0, 0.0, 1.0], Some(read)),
    }
}

/// The value texel of an input only a texture can feed, `default` when none does, and that
/// texture's read.
fn optional_texture_texel(
    default: [f32; 3],
    read: Option<&TextureRead>,
) -> (Texel, Option<&TextureRead>) {
    let [r, g, b] = default;
    ([r, g, b, flag(read.is_some())], read)
}

fn channel_number(channel: TextureChannel) -> f32 {
    match channel {
        TextureChannel::Rgb => 0.0,
        TextureChannel::R => 1.0,
        TextureChannel::G => 2.0,
        TextureChannel::B => 3.0,
        TextureChannel::A => 4.0,
    }
}

fn wrap_number(wrap: TextureWrap) -> f32 {
    match wrap {
        TextureWrap::Repeat => 0.0,
        TextureWrap::Clamp => 1.0,
        TextureWrap::Mirror => 2.0,
        TextureWrap::Black => 3.0,
    }
}

/// The four texels after a material input's value: the index of its texture in `images`, its
/// scale, its bias and how it is read, all zero for an input no texture feeds.
fn texture_read_texels(read: Option<&TextureRead>) -> [Texel; 4] {
    let Some(read) = read else {
        return [[0.0; 4]; 4];
    };
    [
        [read.texture as f32, 0.0, 0.0, 0.0],
        read.scale,
        read.bias,
        [
            channel_number(read.channel),
            flag(read.srgb),
            wrap_number(read.wrap[0]),
            wrap_number(read.wrap[1]),
        ],
    ]
}

/// How many cells a camera card's grid has along each side, so its depth picture bends it
/// smoothly.
const CARD_GRID_CELLS: usize = 48;

/// How many corners a camera card's grid takes, and its shadow's again.
const CORNERS_PER_CARD: usize = corners_per_grid(CARD_GRID_CELLS);

/// How many corners a square grid of `cells` cells along each side takes: two triangles a cell.
const fn corners_per_grid(cells: usize) -> usize {
    cells * cells * 6
}

/// Each corner of a square grid of `cells` cells along each side, as the column and row of its
/// cell and its own, its cells row by row and each cell's two triangles counter-clockwise seen
/// with columns running right and rows up.
fn grid_corners(cells: usize) -> impl Iterator<Item = ([usize; 2], [usize; 2])> {
    (0..cells).flat_map(move |row| {
        (0..cells).flat_map(move |column| {
            [(0, 0), (1, 0), (1, 1), (0, 0), (1, 1), (0, 1)]
                .map(|(across, up)| ([column, row], [column + across, row + up]))
        })
    })
}

/// How many grids `drawing`'s camera cards draw: each card, and the shadow of each that casts
/// one.
fn card_grid_count(drawing: &SceneDrawing) -> usize {
    drawing.cards.len() + drawing.cards.iter().filter(|card| card.cast_shadow).count()
}

/// A camera background's quad, two triangles, by the texture coordinates of its corners.
const BACKGROUND_CORNERS: [[f32; 2]; 6] = [
    [0.0, 0.0],
    [1.0, 0.0],
    [1.0, 1.0],
    [0.0, 0.0],
    [1.0, 1.0],
    [0.0, 1.0],
];

/// How many corners a camera background's quad takes.
const CORNERS_PER_BACKGROUND: usize = BACKGROUND_CORNERS.len();

/// How many mesh records `drawing` lays out: one for each mesh, head occluder, face grid, camera
/// background and card grid.
fn mesh_record_count(drawing: &SceneDrawing) -> usize {
    drawing.meshes.len()
        + drawing.occluders.len()
        + face_grid_count(drawing)
        + drawing.backgrounds.len()
        + card_grid_count(drawing)
}

/// The faces `mesh` is laid out to draw, once for each layout: a double-sided see-through mesh
/// is laid out twice, its faces turned away from the eye first, so its faces turned toward the
/// eye are laid over them.
fn faces_drawn(mesh: &DrawnMesh, see_through: bool) -> &'static [f32] {
    if see_through && mesh.double_sided {
        &[FACES_TURNED_AWAY, FACES_TURNED_TOWARD]
    } else {
        &[FACES_OF_THE_MESH]
    }
}

/// How many corners `drawing`'s meshes, head occluders, face grids, camera backgrounds and camera
/// cards hold, three to a triangle.
fn corner_count(drawing: &SceneDrawing) -> usize {
    drawing
        .meshes
        .iter()
        .map(|mesh| mesh.positions.len() * faces_drawn(mesh, is_see_through(drawing, mesh)).len())
        .chain(
            drawing
                .occluders
                .iter()
                .map(|occluder| occluder.positions.len()),
        )
        .sum::<usize>()
        + face_grid_count(drawing) * CORNERS_PER_FACE
        + drawing.backgrounds.len() * CORNERS_PER_BACKGROUND
        + card_grid_count(drawing) * CORNERS_PER_CARD
}

/// A camera background as the quad the vertex stage spreads over the picture, from its
/// texture coordinates alone.
fn background_quad(background: &DrawnBackground) -> DrawnMesh {
    DrawnMesh {
        path: background.path.clone(),
        world: Mat4d::IDENTITY,
        positions: BACKGROUND_CORNERS.map(|[u, v]| [u, v, 0.0]).to_vec().into(),
        normals: vec![[0.0, 0.0, 1.0]; CORNERS_PER_BACKGROUND].into(),
        texture_coordinates: BACKGROUND_CORNERS.to_vec().into(),
        tangents: flat_grid_tangents(CORNERS_PER_BACKGROUND),
        material: None,
        display_color: [1.0; 3],
        double_sided: true,
        corner_points: Vec::new().into(),
        blend_shapes: None,
        skin: None,
    }
}

/// The widest a card's video is taken to be for its height, as 16:9 is, for the bounds a
/// scene is framed by: the vertex stage widens the card to its video's shape, which the
/// drawing does not know.
const CARD_WIDEST_ASPECT: f32 = 16.0 / 9.0;

/// The corners of the box `card` can reach in its own space: as wide as the widest video it
/// is taken to show, as tall as its height, and out along its front as far as its relief
/// pushes it.
fn card_reach(card: &DrawnCard, up_axis: UpAxis) -> [[f32; 3]; 8] {
    let half_width = card.height * CARD_WIDEST_ASPECT / 2.0;
    let out = [card.relief.min(0.0), card.relief.max(0.0)];
    std::array::from_fn(|corner| {
        let across = if corner & 1 == 0 {
            -half_width
        } else {
            half_width
        };
        let up = if corner & 2 == 0 { 0.0 } else { card.height };
        let toward_the_front = out[corner >> 2];
        match up_axis {
            UpAxis::Y => [across, up, toward_the_front],
            UpAxis::Z => [across, -toward_the_front, up],
        }
    })
}

/// What one drawn grid of triangles is: a mesh of the stage, a head occluder, the grid of a live
/// face, a camera background or a camera card by its number from 0 among `card_paths`, or the
/// caster of a card's shadow.
#[derive(Debug, Clone, Copy)]
enum DrawnGridKind {
    Mesh,
    /// A mesh under the instanced object of this index, drawn once for each of its copies in a
    /// draw of its own: its record names the object, from 1, in its skin texel's fourth number.
    Instanced {
        object: usize,
    },
    Occluder,
    /// A face's record holds its projection's lens and depth after each row of its normal
    /// transform, its front plane's offset as its relief, and which way the face looks as its
    /// colour, none of which an occluder needs.
    Face {
        projection: FaceProjection,
    },
    Background {
        number: usize,
    },
    Card {
        number: usize,
        relief: f32,
    },
    /// Drawn only into the card shadow atlas, where its record's colour holds the card's shadow
    /// strength.
    Shadow {
        number: usize,
        relief: f32,
        strength: f32,
    },
}

/// The kind a mesh record names, in the fourth component of its display colour texel, of a
/// surface lit and drawn in the scene: a mesh, a camera card or its shadow's caster.
pub const GRID_KIND_SURFACE: usize = 0;
/// The kind of a camera background, drawn behind everything as tall as the picture.
pub const GRID_KIND_BACKGROUND: usize = 1;
/// The kind of a head occluder, which hides what is behind it and draws no colour.
pub const GRID_KIND_OCCLUDER: usize = 2;
/// The kind of the grid of a live face, which the vertex stage lays over the face points wired
/// into Scene Render and which then hides what is behind it as a head occluder does.
pub const GRID_KIND_FACE: usize = 3;

impl DrawnGridKind {
    /// The card and relief its mesh record holds for the shaders: 0 for a mesh or an occluder, a
    /// card's or background's number from 1, a card's number negated for its shadow's caster, and no card
    /// and the offset of its front plane for a face.
    fn card_and_relief(self) -> [f32; 2] {
        match self {
            Self::Mesh | Self::Instanced { .. } | Self::Occluder => [0.0, 0.0],
            Self::Face { projection } => [0.0, projection.front_plane[3]],
            Self::Background { number } => [number as f32 + 1.0, 0.0],
            Self::Card { number, relief } => [number as f32 + 1.0, relief],
            Self::Shadow { number, relief, .. } => [-(number as f32 + 1.0), relief],
        }
    }

    /// The kind its mesh record names for the shaders.
    fn grid_kind_number(self) -> f32 {
        let kind = match self {
            Self::Background { .. } => GRID_KIND_BACKGROUND,
            Self::Occluder => GRID_KIND_OCCLUDER,
            Self::Face { .. } => GRID_KIND_FACE,
            Self::Mesh | Self::Instanced { .. } | Self::Card { .. } | Self::Shadow { .. } => {
                GRID_KIND_SURFACE
            }
        };
        kind as f32
    }

    /// What its mesh record holds for the shaders after each row of its normal transform: a
    /// face's lens and depth, and 0 for any other grid.
    fn after_the_normal_rows(self) -> [f32; 3] {
        match self {
            Self::Face { projection } => projection.lens_and_depth,
            _ => [0.0; 3],
        }
    }

    /// The colour its mesh record holds for the shaders: `mesh`'s display colour, which way a
    /// face looks, or a card shadow's strength.
    fn record_colour(self, mesh: &DrawnMesh) -> [f32; 3] {
        match self {
            Self::Face { projection } => {
                let [x, y, z, _] = projection.front_plane;
                [x, y, z]
            }
            Self::Shadow { strength, .. } => [strength, 0.0, 0.0],
            _ => mesh.display_color,
        }
    }

    /// Whether its corners stand in the scene and are framed: a background is spread over the
    /// picture, a shadow's caster is drawn only into the card shadow atlas, an occluder or a
    /// face is never seen, and an instanced mesh stands only where its copies are placed.
    fn is_framed(self) -> bool {
        matches!(self, Self::Mesh | Self::Card { .. })
    }
}

/// `card` as a grid of triangles standing on its origin along `up_axis`, `card.height` tall
/// and square, its front facing +Z in a Y-up stage and -Y in a Z-up one. The vertex stage
/// widens it to its video's shape and pushes it into relief by its depth picture.
fn card_grid(card: &DrawnCard, up_axis: UpAxis) -> DrawnMesh {
    let cells = CARD_GRID_CELLS as f32;
    let place = |column: usize, row: usize| {
        let (u, v) = (column as f32 / cells, row as f32 / cells);
        let across = (u - 0.5) * card.height;
        let up = v * card.height;
        let position = match up_axis {
            UpAxis::Y => [across, up, 0.0],
            UpAxis::Z => [across, 0.0, up],
        };
        (position, [u, v])
    };
    let normal = match up_axis {
        UpAxis::Y => [0.0, 0.0, 1.0],
        UpAxis::Z => [0.0, -1.0, 0.0],
    };
    // Counter-clockwise seen from the front.
    let (positions, texture_coordinates): (Vec<_>, Vec<_>) = grid_corners(CARD_GRID_CELLS)
        .map(|(_, [column, row])| place(column, row))
        .unzip();
    DrawnMesh {
        path: card.path.clone(),
        world: card.world,
        normals: vec![normal; positions.len()].into(),
        tangents: flat_grid_tangents(positions.len()),
        positions: positions.into(),
        texture_coordinates: texture_coordinates.into(),
        material: None,
        // The record's colour, which a card's video is multiplied by.
        display_color: card.video_gain,
        double_sided: true,
        corner_points: Vec::new().into(),
        blend_shapes: None,
        skin: None,
    }
}

impl DrawingTextures {
    /// Refuses `drawing` when it has more than `most_triangles` triangles, or records that
    /// would take more than `longest` rows, saying what it holds and how much fits, before
    /// anything is laid out.
    pub fn check_it_fits(
        drawing: &SceneDrawing,
        most_triangles: usize,
        longest: usize,
    ) -> Result<(), SceneRefusal> {
        let triangles = corner_count(drawing) / 3;
        if triangles > most_triangles {
            return Err(SceneRefusal::TooLargeToDraw {
                triangles,
                most: most_triangles,
            });
        }
        let record_texels = mesh_record_count(drawing) * TEXELS_PER_MESH
            + drawing.materials.len() * TEXELS_PER_MATERIAL
            + drawing.lights.len() * TEXELS_PER_LIGHT
            + weight_and_joint_texel_count(drawing);
        if record_texels.div_ceil(DATA_TEXTURE_WIDTH) > longest {
            return Err(SceneRefusal::TooManyRecordsToDraw {
                texels: record_texels,
                most: longest * DATA_TEXTURE_WIDTH,
            });
        }
        let most_deformation_texels =
            MOST_DEFORMATION_TEXELS.min(longest.saturating_mul(DATA_TEXTURE_WIDTH));
        let deformation_texels = deformation_texel_count(drawing);
        if deformation_texels > most_deformation_texels {
            return Err(SceneRefusal::TooManyDeformationsToDraw {
                texels: deformation_texels,
                most: most_deformation_texels,
            });
        }
        Ok(())
    }

    /// `drawing` laid out as the vertices and textures the shaders read, keeping `earlier`'s
    /// deformations when they hold its blend shapes' offsets and skins' joints, and its vertices
    /// when they hold its corners: the deformations without laying them out again when they were
    /// laid out from the same geometry generation, and the vertices when they were laid out from
    /// the same geometry generation drawing the same grids.
    pub fn of(drawing: &SceneDrawing, earlier: EarlierLayout) -> Self {
        let EarlierLayout {
            deformations: earlier_deformations,
            vertices: earlier_vertices,
        } = earlier;
        let kept_deformations = earlier_deformations.clone().filter(|earlier| {
            drawing.geometry_generation.is_some()
                && earlier.geometry_generation == drawing.geometry_generation
        });
        // The deformations' texels, laid out only where the earlier ones are not kept, and how
        // many there are.
        let mut deformations: Vec<Texel> = match kept_deformations {
            Some(_) => Vec::new(),
            None => Vec::with_capacity(deformation_texel_count(drawing)),
        };
        // Each mesh's blend shape weights and joint transforms, and the record texel that names
        // where they land once the lights are laid out.
        let mut weights_of_each_mesh: Vec<(usize, &[f32])> = Vec::new();
        let mut joints_of_each_mesh: Vec<(usize, &[Mat4d])> = Vec::new();

        let mut records: Vec<Texel> = Vec::new();
        let mut bounds = Range3d::EMPTY;
        let card_grids: Vec<DrawnMesh> = drawing
            .cards
            .iter()
            .map(|card| card_grid(card, drawing.up_axis))
            .collect();
        let background_quads: Vec<DrawnMesh> =
            drawing.backgrounds.iter().map(background_quad).collect();
        let face_grids = face_grids(drawing);
        // Each camera background first, behind everything, as its number from 1 after the
        // cards'; each head occluder and face grid, before what they hide; each mesh; then each
        // card as its number from 1 and its relief, then the caster of each card's shadow, a copy
        // of the card as its negated number, all together, so the card shadow pass draws them
        // alone; and last each see-through mesh, laid over everything that shows through it.
        let cards = drawing.cards.iter().zip(&card_grids).enumerate();
        let in_stage_order: Vec<(&DrawnMesh, DrawnGridKind)> =
            background_quads
                .iter()
                .enumerate()
                .map(|(index, quad)| {
                    let number = drawing.cards.len() + index;
                    (quad, DrawnGridKind::Background { number })
                })
                .chain(
                    drawing
                        .occluders
                        .iter()
                        .map(|occluder| (occluder, DrawnGridKind::Occluder)),
                )
                .chain(face_grids.iter().map(|(grid, projection)| {
                    (
                        grid,
                        DrawnGridKind::Face {
                            projection: *projection,
                        },
                    )
                }))
                .chain(
                    drawing
                        .meshes
                        .iter()
                        .filter(|mesh| drawing.instanced_object_of(&mesh.path).is_none())
                        .map(|mesh| (mesh, DrawnGridKind::Mesh)),
                )
                // Each instanced object's meshes together, so a draw of its corners draws them
                // alone.
                .chain((0..drawing.instanced.len()).flat_map(|object| {
                    drawing
                        .meshes
                        .iter()
                        .filter(move |mesh| drawing.instanced_object_of(&mesh.path) == Some(object))
                        .map(move |mesh| (mesh, DrawnGridKind::Instanced { object }))
                }))
                .chain(cards.clone().map(|(number, (card, grid))| {
                    let relief = card.relief;
                    (grid, DrawnGridKind::Card { number, relief })
                }))
                .chain(cards.filter(|(_, (card, _))| card.cast_shadow).map(
                    |(number, (card, grid))| {
                        let (relief, strength) = (card.relief, card.shadow_strength);
                        (
                            grid,
                            DrawnGridKind::Shadow {
                                number,
                                relief,
                                strength,
                            },
                        )
                    },
                ))
                .collect();
        // Where each grid's blend shapes and skin start in the deformations texture, laid out
        // in stage order, so a change of the order they are drawn in keeps the layout.
        let mut deformations_at: Vec<[usize; 2]> = Vec::with_capacity(in_stage_order.len());
        let mut deformation_texels = 0;
        for (mesh, _) in &in_stage_order {
            let blend_shapes_at = deformation_texels;
            if let Some(shapes) = &mesh.blend_shapes {
                deformation_texels += shapes.offsets.len() * TEXELS_PER_BLEND_SHAPE_POINT;
                if kept_deformations.is_none() {
                    for (offset, normal_offset) in
                        shapes.offsets.iter().zip(shapes.normal_offsets.iter())
                    {
                        let [x, y, z] = *offset;
                        deformations.push([x, y, z, 0.0]);
                        let [x, y, z] = *normal_offset;
                        deformations.push([x, y, z, 0.0]);
                    }
                }
            }
            let skin_at = deformation_texels;
            if let Some(skin) = &mesh.skin {
                deformation_texels += skin.joint_indices.len() * TEXELS_PER_SKINNED_POINT;
                if kept_deformations.is_none() {
                    for (joints, weights) in
                        skin.joint_indices.iter().zip(skin.joint_weights.iter())
                    {
                        deformations.push(joints.map(|joint| joint as f32));
                        deformations.push(*weights);
                    }
                }
            }
            deformations_at.push([blend_shapes_at, skin_at]);
        }
        let is_drawn_see_through = |(mesh, grid_kind): &(&DrawnMesh, DrawnGridKind)| {
            matches!(grid_kind, DrawnGridKind::Mesh) && is_see_through(drawing, mesh)
        };
        let (last, first): (Vec<_>, Vec<_>) = in_stage_order
            .iter()
            .zip(deformations_at)
            .partition(|(grid, _)| is_drawn_see_through(grid));
        let first_see_through = first.len();
        let drawn: Vec<_> = first.into_iter().chain(last).collect();
        let grids: Vec<_> = drawn.iter().map(|(grid, _)| *grid).collect();
        let vertices = Vertices::of_or_kept(drawing, &grids, first_see_through, earlier_vertices);
        let mut mesh_paths = Vec::with_capacity(mesh_record_count(drawing));
        let mut see_through_corners = Vec::new();
        let mut materialx_corners = std::collections::BTreeMap::new();
        let mut card_shadow_casters: Option<Range<usize>> = None;
        let mut instanced_corners: Vec<Range<usize>> = vec![0..0; drawing.instanced.len()];
        for (mesh_index, ((&(mesh, grid_kind), [blend_shapes_at, skin_at]), grid_corners)) in
            drawn.into_iter().zip(&vertices.grids).enumerate()
        {
            let see_through = mesh_index >= first_see_through;
            let GridCorners {
                corners,
                local_bounds,
            } = grid_corners;
            let placed = (!local_bounds.is_empty()).then(|| local_bounds.transformed(mesh.world));
            if grid_kind.is_framed()
                && let Some(placed) = placed
            {
                bounds = bounds.union(placed);
            }
            if matches!(grid_kind, DrawnGridKind::Shadow { .. }) {
                card_shadow_casters = Some(match card_shadow_casters {
                    Some(casters) => casters.start..corners.end,
                    None => corners.clone(),
                });
            }
            if let DrawnGridKind::Instanced { object } = grid_kind {
                let held = &mut instanced_corners[object];
                *held = if held.start == held.end {
                    corners.clone()
                } else {
                    held.start..corners.end
                };
            }
            if matches!(grid_kind, DrawnGridKind::Mesh) && !see_through {
                note_the_materialx_corners(&mut materialx_corners, drawing, mesh, corners);
            }
            if see_through {
                see_through_corners.push(SeeThroughCorners {
                    first_corner: corners.start,
                    corner_count: corners.len(),
                    middle: placed.map_or([0.0; 3], |placed| placed.midpoint().into()),
                });
            }
            for row in 0..4 {
                records.push(std::array::from_fn(|column| {
                    mesh.world[(row, column)] as f32
                }));
            }
            for (row, after) in normal_transform(&mesh.world)
                .into_iter()
                .zip(grid_kind.after_the_normal_rows())
            {
                let [a, b, c] = row.map(|value| value as f32);
                records.push([a, b, c, after]);
            }
            let material = mesh.material.map_or(-1.0, |index| index as f32);
            let [card, relief] = grid_kind.card_and_relief();
            records.push([material, flag(mesh.double_sided), card, relief]);
            let [r, g, b] = grid_kind.record_colour(mesh);
            records.push([r, g, b, grid_kind.grid_kind_number()]);
            match &mesh.blend_shapes {
                Some(shapes) => {
                    weights_of_each_mesh.push((records.len(), &shapes.weights));
                    records.push([
                        blend_shapes_at as f32,
                        shapes.point_count as f32,
                        shapes.weights.len() as f32,
                        0.0,
                    ]);
                }
                None => records.push([0.0; 4]),
            }
            let instanced_object = match grid_kind {
                DrawnGridKind::Instanced { object } => object as f32 + 1.0,
                _ => 0.0,
            };
            match &mesh.skin {
                Some(skin) => {
                    joints_of_each_mesh.push((records.len(), &skin.joint_transforms));
                    records.push([
                        skin_at as f32,
                        skin.joint_transforms.len() as f32,
                        0.0,
                        instanced_object,
                    ]);
                }
                None => records.push([0.0, 0.0, 0.0, instanced_object]),
            }
            mesh_paths.push(mesh.path.clone());
        }

        for card in &drawing.cards {
            for corner in card_reach(card, drawing.up_axis) {
                bounds.extend_by(card.world.transform(corner.map(f64::from).into()));
            }
        }

        let first_material_texel = records.len();
        for material in &drawing.materials {
            // The threshold, and 1 where the opacity fades all of the surface's light.
            let presence = f32::from(u8::from(material.opacity_mode == OpacityMode::Presence));
            records.push([material.opacity_threshold, presence, 0.0, 0.0]);
            let rgb = |value: [f32; 3]| value;
            let number = |value: f32| [value, value, value];
            let inputs: [(Texel, Option<&TextureRead>); MATERIAL_INPUTS] = [
                input_texel(&material.base_color, rgb),
                input_texel(&material.opacity, number),
                input_texel(&material.metallic, number),
                input_texel(&material.roughness, number),
                input_texel(&material.emissive, rgb),
                optional_texture_texel([0.0, 0.0, 1.0], material.normal.as_ref()),
                optional_texture_texel([1.0, 1.0, 1.0], material.occlusion.as_ref()),
            ];
            for (value, read) in inputs {
                records.push(value);
                records.extend(texture_read_texels(read));
            }
        }

        let first_light_texel = records.len();
        let environment = laid_out_environment(drawing);
        light_records::push_light_records(&mut records, drawing, environment.as_ref());

        for (blend_shape_texel, weights) in weights_of_each_mesh {
            records[blend_shape_texel][3] = records.len() as f32;
            for some in weights.chunks(WEIGHTS_PER_TEXEL) {
                let mut texel = [0.0; 4];
                texel[..some.len()].copy_from_slice(some);
                records.push(texel);
            }
        }
        for (skin_texel, joints) in joints_of_each_mesh {
            records[skin_texel][2] = records.len() as f32;
            for joint in joints {
                for column in 0..TEXELS_PER_JOINT {
                    records.push(std::array::from_fn(|row| joint[(row, column)] as f32));
                }
            }
        }

        Self {
            corner_count: vertices.corner_count(),
            vertices,
            records: FloatTexture::of(&records),
            deformations: kept_deformations.unwrap_or_else(|| {
                Deformations::of_or_kept(
                    &deformations,
                    drawing.geometry_generation,
                    earlier_deformations,
                )
            }),
            first_material_texel,
            first_light_texel,
            light_count: drawing.lights.len(),
            images: drawing.textures.clone(),
            bounds: (!bounds.is_empty()).then_some(bounds),
            camera: drawing.camera.clone(),
            up_axis: drawing.up_axis,
            mesh_paths,
            card_paths: drawing
                .cards
                .iter()
                .map(|card| card.path.clone())
                .chain(
                    drawing
                        .backgrounds
                        .iter()
                        .map(|background| background.path.clone()),
                )
                .collect(),
            see_through: see_through_corners,
            materialx_corners: materialx_corners.into_values().collect(),
            card_shadow_casters: card_shadow_casters.unwrap_or(0..0),
            instanced: drawing
                .instanced
                .iter()
                .cloned()
                .zip(instanced_corners)
                .collect(),
            environment,
        }
    }
}

#[cfg(test)]
mod face_grid_tests;
#[cfg(test)]
mod instanced_tests;
#[cfg(test)]
mod see_through_tests;
#[cfg(test)]
mod skinning_tests;
#[cfg(test)]
mod tests;
