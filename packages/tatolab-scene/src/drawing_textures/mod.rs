// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A stage's drawing laid out as the textures a Scene Render node's shaders read, so a whole
//! scene draws in one draw call whatever it holds:
//!
//! - the corners texture, three RGBA float texels a corner: its position and the index of its
//!   mesh, its normal, and its texture coordinates;
//! - the records texture, RGBA float texels holding each mesh's transforms, material index and
//!   display colour, then each material's inputs, then each light;
//! - the atlas, every texture a material reads packed side by side into one RGBA image, each
//!   read naming the rectangle its texture fills.
//!
//! A texel at index `i` of a float texture sits at column `i % DATA_TEXTURE_WIDTH`, row
//! `i / DATA_TEXTURE_WIDTH`.

mod atlas;
mod drawing_view;

use openusd::gf::Mat4d;

pub use drawing_view::{DrawingView, drawing_view};

use crate::scene_drawing::{
    DrawnCamera, MaterialInput, SceneDrawing, TextureChannel, TextureRead, TextureWrap, UpAxis,
};

/// How many texels wide each float texture is.
pub const DATA_TEXTURE_WIDTH: usize = 4096;

/// How many texels a corner takes in the corners texture.
pub const TEXELS_PER_CORNER: usize = 3;

/// How many texels a mesh takes in the records texture: four rows of its transform, three of
/// the transform its normals take, its material and its display colour.
pub const TEXELS_PER_MESH: usize = 9;

/// How many texels one material input takes: its value, then the rectangle its texture fills
/// in the atlas, the texture's scale, its bias, and how it is read.
pub const TEXELS_PER_MATERIAL_INPUT: usize = 5;

/// The material inputs, in the order a material record holds them.
pub const MATERIAL_INPUTS: usize = 7;

/// How many texels a material takes in the records texture: its opacity threshold, then each
/// input.
pub const TEXELS_PER_MATERIAL: usize = 1 + MATERIAL_INPUTS * TEXELS_PER_MATERIAL_INPUT;

/// How many texels a light takes in the records texture: its kind and size, its colour, where
/// it is and which way it faces.
pub const TEXELS_PER_LIGHT: usize = 4;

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

/// The box a scene's meshes fill, in the stage's space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds {
    pub lowest: [f64; 3],
    pub highest: [f64; 3],
}

impl Bounds {
    /// Its centre.
    pub fn centre(&self) -> [f64; 3] {
        [0, 1, 2].map(|axis| (self.lowest[axis] + self.highest[axis]) / 2.0)
    }

    /// Half the length of its diagonal: the radius of a sphere around it.
    pub fn radius(&self) -> f64 {
        let squared: f64 = (0..3)
            .map(|axis| (self.highest[axis] - self.lowest[axis]) / 2.0)
            .map(|half| half * half)
            .sum();
        squared.sqrt()
    }

    /// Its eight corners.
    pub fn corners(&self) -> [[f64; 3]; 8] {
        std::array::from_fn(|index| {
            [0, 1, 2].map(|axis| {
                if index & (1 << axis) == 0 {
                    self.lowest[axis]
                } else {
                    self.highest[axis]
                }
            })
        })
    }
}

/// A stage's drawing as the textures the Scene Render node's shaders read.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawingTextures {
    pub corners: FloatTexture,
    /// How many corners the corners texture holds, three to a triangle.
    pub corner_count: usize,
    pub records: FloatTexture,
    /// The index of the first material's first texel in the records texture.
    pub first_material_texel: usize,
    /// The index of the first light's first texel in the records texture.
    pub first_light_texel: usize,
    /// How many lights the records texture holds.
    pub light_count: usize,
    /// Every texture a material reads, packed into one RGBA image, eight bits a channel, row by
    /// row from its top.
    pub atlas: Vec<u8>,
    pub atlas_width: u32,
    pub atlas_height: u32,
    /// The box the meshes fill, or `None` for a stage with no meshes.
    pub bounds: Option<Bounds>,
    /// The camera the stage holds, which the view looks through, if it holds one.
    pub camera: Option<DrawnCamera>,
    pub up_axis: UpAxis,
}

/// The row-vector point `point` under `matrix`.
fn transformed(matrix: &Mat4d, point: [f64; 3]) -> [f64; 3] {
    let landed = matrix.transform(point.into());
    [landed.x, landed.y, landed.z]
}

/// The transform a mesh's normals take under `world`: the inverse transpose of its rotation
/// and scale, as rows, so a normal `n` lands at `n * N` as a point does.
fn normal_transform(world: &Mat4d) -> [[f64; 3]; 3] {
    let inverse = world.inverse().unwrap_or(Mat4d::IDENTITY);
    // Row `r` of the transpose of the inverse is column `r` of the inverse.
    std::array::from_fn(|row| std::array::from_fn(|column| inverse[(column, row)]))
}

/// The value texel of a material input, its fourth float saying whether a texture feeds it.
fn value_texel<T: Copy>(input: &MaterialInput<T>, as_rgb: impl Fn(T) -> [f32; 3]) -> Texel {
    match input {
        MaterialInput::Value(value) => {
            let [r, g, b] = as_rgb(*value);
            [r, g, b, 0.0]
        }
        MaterialInput::Texture(_) => [0.0, 0.0, 0.0, 1.0],
    }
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

/// The four texels after a material input's value: where its texture sits in the atlas, its
/// scale, its bias and how it is read, all zero for an input no texture feeds.
fn texture_read_texels(read: Option<&TextureRead>, rectangles: &[[f32; 4]]) -> [Texel; 4] {
    let Some(read) = read else {
        return [[0.0; 4]; 4];
    };
    let rectangle = rectangles.get(read.texture).copied().unwrap_or([0.0; 4]);
    [
        rectangle,
        read.scale,
        read.bias,
        [
            channel_number(read.channel),
            if read.srgb { 1.0 } else { 0.0 },
            wrap_number(read.wrap[0]),
            wrap_number(read.wrap[1]),
        ],
    ]
}

fn texture_of<T>(input: &MaterialInput<T>) -> Option<&TextureRead> {
    match input {
        MaterialInput::Value(_) => None,
        MaterialInput::Texture(read) => Some(read),
    }
}

/// The kind number a light record starts with.
fn light_kind_number(kind: crate::scene_drawing::DrawnLightKind) -> (f32, f32) {
    use crate::scene_drawing::DrawnLightKind;
    match kind {
        DrawnLightKind::Distant => (0.0, 0.0),
        DrawnLightKind::Sphere { radius } => (1.0, radius),
        DrawnLightKind::Rect { width, height } => (2.0, (width * height).sqrt() / 2.0),
        DrawnLightKind::Disk { radius } => (3.0, radius),
        DrawnLightKind::Dome => (4.0, 0.0),
    }
}

impl DrawingTextures {
    /// `drawing` laid out as the textures the shaders read.
    pub fn of(drawing: &SceneDrawing) -> Self {
        let packed_atlas = atlas::packed(&drawing.textures);

        let mut corners: Vec<Texel> = Vec::new();
        let mut records: Vec<Texel> = Vec::new();
        let mut bounds: Option<Bounds> = None;
        for (mesh_index, mesh) in drawing.meshes.iter().enumerate() {
            for ((position, normal), coordinates) in mesh
                .positions
                .iter()
                .zip(&mesh.normals)
                .zip(&mesh.texture_coordinates)
            {
                let [x, y, z] = *position;
                corners.push([x, y, z, mesh_index as f32]);
                let [nx, ny, nz] = *normal;
                corners.push([nx, ny, nz, 0.0]);
                let [u, v] = *coordinates;
                corners.push([u, v, 0.0, 0.0]);
                let landed = transformed(&mesh.world, position.map(f64::from));
                let grown = bounds.get_or_insert(Bounds {
                    lowest: landed,
                    highest: landed,
                });
                for (axis, at) in landed.into_iter().enumerate() {
                    grown.lowest[axis] = grown.lowest[axis].min(at);
                    grown.highest[axis] = grown.highest[axis].max(at);
                }
            }
            for row in 0..4 {
                records.push(std::array::from_fn(|column| {
                    mesh.world[(row, column)] as f32
                }));
            }
            for row in normal_transform(&mesh.world) {
                let [a, b, c] = row.map(|value| value as f32);
                records.push([a, b, c, 0.0]);
            }
            let material = mesh.material.map_or(-1.0, |index| index as f32);
            let mirrored = if mesh.world.determinant3() < 0.0 {
                1.0
            } else {
                0.0
            };
            records.push([
                material,
                if mesh.double_sided { 1.0 } else { 0.0 },
                mirrored,
                0.0,
            ]);
            let [r, g, b] = mesh.display_color;
            records.push([r, g, b, 0.0]);
        }

        let first_material_texel = records.len();
        let rectangles = &packed_atlas.rectangles;
        for material in &drawing.materials {
            records.push([material.opacity_threshold, 0.0, 0.0, 0.0]);
            let rgb = |value: [f32; 3]| value;
            let number = |value: f32| [value, value, value];
            let inputs: [(Texel, Option<&TextureRead>); MATERIAL_INPUTS] = [
                (
                    value_texel(&material.base_color, rgb),
                    texture_of(&material.base_color),
                ),
                (
                    value_texel(&material.opacity, number),
                    texture_of(&material.opacity),
                ),
                (
                    value_texel(&material.metallic, number),
                    texture_of(&material.metallic),
                ),
                (
                    value_texel(&material.roughness, number),
                    texture_of(&material.roughness),
                ),
                (
                    value_texel(&material.emissive, rgb),
                    texture_of(&material.emissive),
                ),
                (
                    [
                        0.0,
                        0.0,
                        1.0,
                        if material.normal.is_some() { 1.0 } else { 0.0 },
                    ],
                    material.normal.as_ref(),
                ),
                (
                    [
                        1.0,
                        1.0,
                        1.0,
                        if material.occlusion.is_some() {
                            1.0
                        } else {
                            0.0
                        },
                    ],
                    material.occlusion.as_ref(),
                ),
            ];
            for (value, read) in inputs {
                records.push(value);
                records.extend(texture_read_texels(read, rectangles));
            }
        }

        let first_light_texel = records.len();
        for light in &drawing.lights {
            let (kind, size) = light_kind_number(light.kind);
            let cone = light
                .cone_angle_degrees
                .map_or(-2.0, |degrees| degrees.to_radians().cos());
            records.push([kind, light.intensity, cone, size]);
            let [r, g, b] = light.color;
            records.push([r, g, b, 0.0]);
            let [x, y, z] = transformed(&light.world, [0.0; 3]).map(|value| value as f32);
            records.push([x, y, z, 0.0]);
            // A light faces its -Z.
            let facing = light.world.transform_dir([0.0, 0.0, -1.0].into());
            let length = (facing.x * facing.x + facing.y * facing.y + facing.z * facing.z)
                .sqrt()
                .max(f64::EPSILON);
            records.push([
                (facing.x / length) as f32,
                (facing.y / length) as f32,
                (facing.z / length) as f32,
                0.0,
            ]);
        }

        Self {
            corner_count: corners.len() / TEXELS_PER_CORNER,
            corners: FloatTexture::of(&corners),
            records: FloatTexture::of(&records),
            first_material_texel,
            first_light_texel,
            light_count: drawing.lights.len(),
            atlas: packed_atlas.rgba,
            atlas_width: packed_atlas.width,
            atlas_height: packed_atlas.height,
            bounds,
            camera: drawing.camera.clone(),
            up_axis: drawing.up_axis,
        }
    }
}

#[cfg(test)]
mod tests;
