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
//!   camera card or background number, display color and kind and where its blend shapes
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

mod deformations;
mod displaced_surfaces;
mod drawing_view;
mod drawn_grid_kind;
mod environment;
mod face_grid;
mod glow_a_light_stands_on;
mod glowing_objects;
mod images_read;
mod laid_out_vertices;
mod light_records;
mod material_records;
mod materialx_corners;
mod moved_meshes;
mod posed_meshes;
mod preview_surface_corners;
mod simpler_meshes;
mod surface_corners;
mod vertices_shared;

pub use deformations::Deformations;
pub(crate) use deformations::{
    MOST_TEXELS_OF_DIVIDED_SECOND_COORDINATES, deformation_texel_count, deformation_texels_of,
    divides_second_coordinates,
};
use glow_a_light_stands_on::{LightsOnGlows, glow_to_stand_on};
pub use glowing_objects::GlowingPart;
use glowing_objects::glowing_parts_of;
pub use light_records::PlacedLight;
pub use materialx_corners::MaterialXCorners;
use materialx_corners::note_the_materialx_corners;
pub use moved_meshes::{LightShining, LightsShining, PlacedRecord, PrimsMoved, ShownWhere};
use posed_meshes::{PoseHeld, joint_texels, weight_texels};
pub use preview_surface_corners::PreviewSurfaceCorners;
use preview_surface_corners::note_the_preview_surface_corners;
use surface_corners::CornersDrawn;
pub use surface_corners::{CopiedCorners, SurfaceCorners};

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use openusd::gf::{Mat4d, Range3d};

pub use drawing_view::{DrawingView, ViewCamera, drawing_view, editor_drawing_view};
pub use environment::LaidOutEnvironment;
use environment::laid_out_environment;
pub use face_grid::FACE_GRID_CELLS;
use face_grid::{CORNERS_PER_FACE, face_grid_count, face_grids};
pub use images_read::ImagesRead;

use displaced_surfaces::heights_moving;
use drawn_grid_kind::DrawnGridKind;
pub use drawn_grid_kind::{
    GRID_KIND_BACKGROUND, GRID_KIND_FACE, GRID_KIND_OCCLUDER, GRID_KIND_SURFACE,
};
pub use laid_out_vertices::Vertices;
use laid_out_vertices::{GridCorners, extents_texel, mesh_corner_count};
pub(crate) use laid_out_vertices::{
    second_coordinate_texels_of, triangle_count, triangles_laid_out,
};
pub use light_records::TEXELS_PER_LIGHT;
use light_records::light_named;
use material_records::push_material_records;
pub use material_records::{
    READ_AT_THE_FIRST_SET, READ_AT_THE_SECOND_SET, TEXELS_PER_MATERIAL, TEXELS_PER_MATERIAL_INPUT,
};

use crate::scene_drawing::{
    DrawnBackground, DrawnCamera, DrawnCard, DrawnMesh, DrawnTexture, MaterialInput, SceneDrawing,
    UpAxis,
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

/// The most triangles a Scene Render draws, so its vertices stay under 900 MB on the GPU.
pub const MOST_TRIANGLES: usize = 4_000_000;

/// How many texels a mesh takes in the records texture: four rows of its transform, three of
/// the transform its normals take, its material, its display color, its blend shapes: their
/// first texel in the deformations texture, the mesh's point count, how many it has and the
/// first texel of their weights in the records texture; and its skin: the first texel of its
/// points' joints in the deformations texture, how many joints it has and the first texel of
/// their transforms in the records texture; and how wide the box of its corners is along each of
/// its own axes, which says how much glass a ray through a clear one crosses; and the mip level its
/// corners read their material's height map at plus one, 0 where no heights move them, whether
/// its glow is told in `glowing_parts`, and, where its material reads a second set of texture
/// coordinates, their first texel in the deformations texture plus one, 0 where it reads one set,
/// and the first of its corners, which that texel starts with.
pub const TEXELS_PER_MESH: usize = 13;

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

/// The most images the shaders read: the length of the array of textures they declare. An image
/// past it is read as white, as an image that cannot be read is. The shaders declare the array
/// twice, and a fragment stage on macOS takes 1,024 samplers in all.
pub const MOST_IMAGES: usize = 448;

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

/// Whether `mesh` is laid out after the rest, over what is behind it. A mesh drawn as copies is
/// drawn in its own draw, in the order it is laid out, so it is never laid out as one.
fn is_see_through(drawing: &SceneDrawing, mesh: &DrawnMesh) -> bool {
    drawing.instanced_object_of(&mesh.path).is_none() && blends_over_what_is_behind(drawing, mesh)
}

/// Whether `mesh`'s material blends a partly transparent surface over what is behind it: one
/// with no opacity threshold whose opacity is under 1 or read from a texture.
fn blends_over_what_is_behind(drawing: &SceneDrawing, mesh: &DrawnMesh) -> bool {
    mesh.material
        .and_then(|index| drawing.materials.get(index))
        .is_some_and(|material| {
            material.opacity_threshold <= 0.0
                && match material.opacity {
                    MaterialInput::Value(opacity) => opacity < 1.0,
                    MaterialInput::Texture(_) => true,
                }
        })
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
    /// Every blend shape's offsets, every skinned point's joints and weights and the second texture
    /// coordinates, shared with the drawing before it when that held the same.
    pub deformations: Arc<Deformations>,
    /// The index of the first material's first texel in the records texture.
    pub first_material_texel: usize,
    /// The index of the first light's first texel in the records texture.
    pub first_light_texel: usize,
    /// The prim path and the kind of each light the records texture holds, by its index.
    pub lights: Vec<(String, &'static str)>,
    /// Every texture a material or a light reads, by the index its records name, each uploaded
    /// at its own resolution; its texels are shared with the stage's decoded textures.
    pub images: Arc<Vec<DrawnTexture>>,
    /// Which of `images` each material's and the lights' records name.
    pub images_read: ImagesRead,
    /// The box the meshes fill in the stage's space, or `None` for a stage with no meshes.
    pub bounds: Option<Range3d>,
    /// Each part of a mesh that glows, whose light the bounce works out from it while no light
    /// stands on the mesh.
    pub glowing_parts: Arc<Vec<GlowingPart>>,
    /// The glowing meshes its lights stand on.
    pub lights_on_glows: LightsOnGlows,
    /// Where each mesh record's grid stands, by its index, as `with_prims_moved` places it.
    pub placed_records: Vec<PlacedRecord>,
    /// Where each light the records texture holds stands, by its index in `lights`.
    pub placed_lights: Vec<PlacedLight>,
    /// The box the camera cards reach in the stage's space, which `bounds` takes in.
    pub reached_by_the_cards: Range3d,
    /// The cameras the stage holds, one of which the view looks through.
    pub cameras: Vec<DrawnCamera>,
    /// Whether the stage holds a face anchor, which the first camera places.
    pub holds_a_face_anchor: bool,
    pub up_axis: UpAxis,
    /// How many of the stage's units a centimeter is.
    pub units_per_centimeter: f64,
    /// The prim path of every mesh by the index its corners name, as an editor names the one a
    /// pick pass drew; a camera card and its shadow name the card.
    pub mesh_paths: Arc<Vec<String>>,
    /// Each mesh's records by its path, as a move of its prim places them.
    pub(crate) records_of_meshes: Arc<HashMap<String, Vec<usize>>>,
    /// The instance each mesh inside one is placed by, by the mesh's path.
    pub instance_of_mesh: Arc<HashMap<String, String>>,
    /// See [`SceneDrawing::drawn_as_nothing`].
    pub drawn_as_nothing: Arc<HashSet<String>>,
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
    /// Each material drawn through a MaterialX document of its own and the corners of the meshes
    /// bound to it, in the order the materials are listed.
    pub materialx_corners: Vec<MaterialXCorners>,
    /// Each Preview Surface translated to MaterialX and the corners of the meshes bound to it,
    /// in the order the materials are listed, after those of the meshes bound to no material.
    pub preview_surface_corners: Vec<PreviewSurfaceCorners>,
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

/// `held` stretched to end where `corners` end, or `corners` where it holds none yet, for grids
/// laid out one after another that a draw of their corners draws together.
fn join(held: &mut Option<Range<usize>>, corners: &Range<usize>) {
    *held = Some(match held.take() {
        Some(held) => held.start..corners.end,
        None => corners.clone(),
    });
}

/// `drawing`'s meshes as they are laid out: those drawn once in stage order, then each instanced
/// object's together, in the order the drawing names the objects, so a draw of one object's
/// corners draws its meshes alone.
fn meshes_in_layout_order(drawing: &SceneDrawing) -> Vec<(&DrawnMesh, DrawnGridKind)> {
    let mut meshes: Vec<(Option<usize>, &DrawnMesh)> = drawing
        .meshes
        .iter()
        .map(|mesh| (drawing.instanced_object_of(&mesh.path), mesh))
        .collect();
    // Stable, so each group keeps its stage order; `None` sorts first.
    meshes.sort_by_key(|(object, _)| *object);
    meshes
        .into_iter()
        .map(|(object, mesh)| match object {
            None => (mesh, DrawnGridKind::Mesh),
            Some(object) => (mesh, DrawnGridKind::Instanced { object }),
        })
        .collect()
}

/// A shader flag: 1 when `on`, 0 when not.
fn flag(on: bool) -> f32 {
    f32::from(u8::from(on))
}

/// The texels a mesh record opens with: the rows of `world`, then the rows of its normal
/// transform, each with what `after_the_normal_rows` sets after its three numbers.
fn transform_texels(world: &Mat4d, after_the_normal_rows: [f32; 3]) -> [Texel; TRANSFORM_TEXELS] {
    let normal_rows = normal_transform(world);
    std::array::from_fn(|texel| match texel {
        0..4 => std::array::from_fn(|column| world[(texel, column)] as f32),
        _ => {
            let [a, b, c] = normal_rows[texel - 4].map(|value| value as f32);
            [a, b, c, after_the_normal_rows[texel - 4]]
        }
    })
}

/// How many texels of a mesh record `transform_texels` writes.
const TRANSFORM_TEXELS: usize = 7;

/// The transform a mesh's normals take under `world`: the inverse transpose of its rotation
/// and scale, as rows, so a normal `n` lands at `n * N` as a point does.
fn normal_transform(world: &Mat4d) -> [[f64; 3]; 3] {
    let inverse = world.inverse_above(0.0).unwrap_or(Mat4d::IDENTITY);
    // Row `r` of the transpose of the inverse is column `r` of the inverse.
    std::array::from_fn(|row| std::array::from_fn(|column| inverse[(column, row)]))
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

/// The faces `mesh`, a grid of `kind`, is laid out to draw, once for each layout: a double-sided
/// mesh `drawn_see_through` is laid out twice, its faces turned away from the eye first, so its
/// faces turned toward the eye are laid over them. A camera card is laid out once: it shows its
/// video from either side.
fn faces_drawn(mesh: &DrawnMesh, kind: DrawnGridKind, drawn_see_through: bool) -> &'static [f32] {
    if drawn_see_through && mesh.double_sided && matches!(kind, DrawnGridKind::Mesh) {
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
        .map(|mesh| mesh_corner_count(drawing, mesh))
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
        second_texture_coordinates: None,
        tangents: flat_grid_tangents(CORNERS_PER_BACKGROUND),
        material: None,
        display_color: [1.0; 3],
        double_sided: true,
        part: 0,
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
        second_texture_coordinates: None,
        material: None,
        // The record's color, which a card's video is multiplied by.
        display_color: card.video_gain,
        double_sided: true,
        part: 0,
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
        let triangles = triangle_count(drawing);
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
                .chain(meshes_in_layout_order(drawing))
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
        let is_drawn_see_through = |&at: &usize| {
            let (mesh, grid_kind) = &in_stage_order[at];
            grid_kind.is_drawn_see_through(is_see_through(drawing, mesh))
        };
        let (last, first): (Vec<usize>, Vec<usize>) =
            (0..in_stage_order.len()).partition(is_drawn_see_through);
        let first_see_through = first.len();
        let in_drawn_order: Vec<usize> = first.into_iter().chain(last).collect();
        let grids: Vec<_> = in_drawn_order
            .iter()
            .map(|&at| &in_stage_order[at])
            .collect();
        let vertices = Vertices::of_or_kept(drawing, &grids, first_see_through, earlier_vertices);
        let kept_deformations = earlier_deformations
            .clone()
            .filter(|earlier| earlier.is_laid_out_from(drawing, &vertices.second_coordinates));
        // The deformations' texels, laid out only where the earlier ones are not kept, and how
        // many there are.
        let mut deformations: Vec<Texel> = match kept_deformations {
            Some(_) => Vec::new(),
            None => Vec::with_capacity(deformation_texel_count(drawing)),
        };
        // Where each grid's blend shapes and skin start in the deformations texture, laid out
        // in stage order, so a change of the order they are drawn in keeps the layout.
        let mut deformations_at: Vec<[usize; 2]> = Vec::with_capacity(in_stage_order.len());
        let mut deformation_texels = 0;
        let mut mesh_before: Option<&str> = None;
        for (mesh, _) in &in_stage_order {
            // The parts a mesh is drawn in follow each other and share its deformations.
            if mesh.part > 0
                && mesh_before == Some(mesh.path.as_str())
                && let Some(&shared) = deformations_at.last()
            {
                deformations_at.push(shared);
                continue;
            }
            mesh_before = Some(&mesh.path);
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
        let first_second_coordinates = deformation_texels;
        if kept_deformations.is_none() {
            deformations.extend(&*vertices.second_coordinates);
        }
        let drawn = in_drawn_order
            .iter()
            .map(|&at| (&in_stage_order[at], deformations_at[at]));
        let mut mesh_paths = Vec::with_capacity(mesh_record_count(drawing));
        let mut glowing_parts = Vec::new();
        let mut placed_records = Vec::with_capacity(mesh_record_count(drawing));
        let mut see_through_corners = Vec::new();
        let mut materialx_corners = std::collections::BTreeMap::new();
        let mut preview_surface_corners = std::collections::BTreeMap::new();
        let mut card_shadow_casters: Option<Range<usize>> = None;
        let mut instanced_corners: Vec<Option<Range<usize>>> = vec![None; drawing.instanced.len()];
        for (mesh_index, ((&(mesh, grid_kind), [blend_shapes_at, skin_at]), grid_corners)) in
            drawn.zip(&vertices.grids).enumerate()
        {
            let see_through = mesh_index >= first_see_through;
            let GridCorners {
                corners,
                local_bounds,
                thickness_within,
                displacement,
                second_coordinates_at,
                ..
            } = grid_corners;
            let heights = heights_moving(drawing, mesh, grid_kind);
            let glows_in = glowing_parts_of(drawing, mesh, grid_kind, mesh_index);
            let mut placed = PlacedRecord {
                world: mesh.world,
                local_bounds: *local_bounds,
                pose: 0,
                framed: grid_kind.is_framed(),
                heights_reach: displacement
                    .and(heights)
                    .map_or(0.0, |heights| heights.reach(&drawing.textures)),
                has_heights: heights.is_some(),
                moves_with_its_prim: matches!(grid_kind, DrawnGridKind::Mesh),
                shown: match grid_kind {
                    DrawnGridKind::Mesh => ShownWhere::InItsBox,
                    DrawnGridKind::Instanced { .. } => ShownWhere::Nowhere,
                    _ => ShownWhere::Anywhere,
                },
                is_hidden: false,
                see_through: None,
                glow: matches!(
                    grid_kind,
                    DrawnGridKind::Mesh | DrawnGridKind::Instanced { .. }
                )
                .then(|| glow_to_stand_on(drawing, mesh, !glows_in.is_empty()))
                .flatten(),
            };
            if let Some(posed) = &grid_corners.posed {
                let held = PoseHeld::by(mesh);
                placed.local_bounds = posed.bounds(local_bounds, &held);
                placed.pose = held.number();
            }
            bounds = bounds.union(placed.framed_bounds());
            if matches!(grid_kind, DrawnGridKind::Shadow { .. }) {
                join(&mut card_shadow_casters, corners);
            }
            if let DrawnGridKind::Instanced { object } = grid_kind {
                join(&mut instanced_corners[object], corners);
            }
            let see_through_mesh = see_through.then(|| SeeThroughCorners {
                first_corner: corners.start,
                corner_count: corners.len(),
                middle: placed.middle(),
            });
            let shaded = match grid_kind {
                DrawnGridKind::Mesh => Some(match &see_through_mesh {
                    Some(mesh) => CornersDrawn::SeeThrough(mesh.clone()),
                    None => CornersDrawn::Opaque(corners.clone()),
                }),
                DrawnGridKind::Instanced { object } => Some(CornersDrawn::Copied(CopiedCorners {
                    object,
                    corners: corners.clone(),
                    see_through: blends_over_what_is_behind(drawing, mesh),
                })),
                _ => None,
            };
            if let Some(shaded) = shaded {
                if mesh
                    .material
                    .and_then(|index| drawing.materials.get(index))
                    .is_some_and(|material| material.materialx().is_some())
                {
                    note_the_materialx_corners(&mut materialx_corners, drawing, mesh, shaded);
                } else {
                    note_the_preview_surface_corners(
                        &mut preview_surface_corners,
                        drawing,
                        mesh,
                        shaded,
                    );
                }
            }
            placed.see_through = see_through_mesh.as_ref().map(|_| see_through_corners.len());
            placed_records.push(placed);
            see_through_corners.extend(see_through_mesh);
            records.extend(transform_texels(
                &mesh.world,
                grid_kind.after_the_normal_rows(),
            ));
            let material = mesh.material.map_or(-1.0, |index| index as f32);
            let [card, relief] = grid_kind.card_and_relief();
            records.push([material, flag(mesh.double_sided), card, relief]);
            let [r, g, b] = grid_kind.record_color(mesh);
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
            let mut skin_texel = [0.0, 0.0, 0.0, grid_kind.instanced_number()];
            if let Some(skin) = &mesh.skin {
                joints_of_each_mesh.push((records.len(), &skin.joint_transforms));
                skin_texel[0] = skin_at as f32;
                skin_texel[1] = skin.joint_transforms.len() as f32;
            }
            records.push(skin_texel);
            records.push(extents_texel(local_bounds, *thickness_within));
            let height_level = displacement.map_or(0.0, |held| held.texels_a_side.log2() + 1.0);
            let [second_coordinates, their_first_corner] = match second_coordinates_at {
                Some(at) => [first_second_coordinates + at + 1, corners.start],
                None => [0; 2],
            };
            records.push([
                height_level,
                0.0,
                second_coordinates as f32,
                their_first_corner as f32,
            ]);
            glowing_parts.extend(glows_in);
            mesh_paths.push(mesh.path.clone());
        }

        let mut reached_by_the_cards = Range3d::EMPTY;
        for card in &drawing.cards {
            for corner in card_reach(card, drawing.up_axis) {
                reached_by_the_cards.extend_by(card.world.transform(corner.map(f64::from).into()));
            }
        }
        bounds = bounds.union(reached_by_the_cards);

        let first_material_texel = records.len();
        push_material_records(&mut records, drawing);

        let first_light_texel = records.len();
        let environment = laid_out_environment(drawing);
        light_records::push_light_records(&mut records, drawing, environment.as_ref());
        let placed_lights: Vec<_> = drawing.lights.iter().map(PlacedLight::of).collect();
        let lights_on_glows =
            LightsOnGlows::found(&placed_lights, &placed_records, &vertices, None);
        lights_on_glows.write_into(
            &mut records,
            &placed_records,
            &placed_lights,
            first_light_texel,
        );

        for (blend_shape_texel, weights) in weights_of_each_mesh {
            records[blend_shape_texel][3] = records.len() as f32;
            records.extend(weight_texels(weights));
        }
        for (skin_texel, joints) in joints_of_each_mesh {
            records[skin_texel][2] = records.len() as f32;
            records.extend(joint_texels(joints));
        }

        let deformations = kept_deformations.unwrap_or_else(|| {
            Deformations::of_or_kept(
                &deformations,
                drawing,
                &vertices.second_coordinates,
                earlier_deformations,
            )
        });

        Self {
            corner_count: vertices.corner_count(),
            vertices,
            records: FloatTexture::of(&records),
            deformations,
            first_material_texel,
            first_light_texel,
            lights: drawing.lights.iter().map(light_named).collect(),
            images: Arc::new(drawing.textures.clone()),
            images_read: ImagesRead::by(drawing),
            bounds: (!bounds.is_empty()).then_some(bounds),
            glowing_parts: Arc::new(glowing_parts),
            lights_on_glows,
            placed_records,
            placed_lights,
            reached_by_the_cards,
            cameras: drawing.cameras.clone(),
            holds_a_face_anchor: drawing.holds_a_face_anchor,
            up_axis: drawing.up_axis,
            units_per_centimeter: drawing.units_per_centimeter,
            records_of_meshes: Arc::new(moved_meshes::records_by_path(&mesh_paths)),
            mesh_paths: Arc::new(mesh_paths),
            instance_of_mesh: Arc::new(drawing.instance_of_mesh.clone()),
            drawn_as_nothing: Arc::new(drawing.drawn_as_nothing.clone()),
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
            preview_surface_corners: preview_surface_corners.into_values().collect(),
            card_shadow_casters: card_shadow_casters.unwrap_or(0..0),
            instanced: drawing
                .instanced
                .iter()
                .cloned()
                .zip(
                    instanced_corners
                        .into_iter()
                        .map(|corners| corners.unwrap_or(0..0)),
                )
                .collect(),
            environment,
        }
    }
}

#[cfg(test)]
mod alike_materials_tests;
#[cfg(test)]
mod blend_shape_tests;
#[cfg(test)]
mod face_grid_tests;
#[cfg(test)]
mod glowing_objects_tests;
#[cfg(test)]
mod instanced_tests;
#[cfg(test)]
mod moved_meshes_tests;
#[cfg(test)]
mod see_through_tests;
#[cfg(test)]
mod simpler_meshes_tests;
#[cfg(test)]
mod skinning_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod texture_coordinates_tests;
#[cfg(test)]
mod vertices_shared_tests;
