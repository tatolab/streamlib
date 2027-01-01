// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! `tatolab.scene._native`: the Scene node's USD stage, in Rust, for its Python node.

mod bytes_handed_to_python;
pub mod drawing_textures;
pub mod gltf_scene_layer;
mod preview_surface_rows;
mod python_values;
pub mod scene_drawing;
pub mod scene_refusal;
pub mod scene_stage;
pub mod scene_stage_layers;
pub mod sound_files;
mod sounds_for_python;

use std::cell::RefCell;
use std::path::PathBuf;

use openusd::gf;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyBytes, PyDict};

use crate::bytes_handed_to_python::{
    float_bytes, meshes_shown_bytes, texels_as_bytes, vertices_of_all_corners,
};
use crate::drawing_textures::{
    DATA_TEXTURE_WIDTH, DrawingTextures, DrawingView, EarlierLayout, ViewCamera,
};
use crate::python_values::{
    PyBounds, PyCameraRow, PyDrawingView, PyMaterialInput, PyPivotAndAxes, PyPose, PyTriple,
    camera_row, driven_value_to_python, named_numbers, py_bounds, py_drawing_view, range_of,
    triple, tuple_of,
};
use crate::scene_refusal::SceneRefusal;
use crate::scene_stage::{MaterialInputValue, MaterialValue};

impl From<SceneRefusal> for PyErr {
    fn from(refusal: SceneRefusal) -> Self {
        PyValueError::new_err(refusal.to_string())
    }
}

/// One Scene node's stage, opened from a scene file under its override layer.
#[pyclass(name = "SceneStage", module = "tatolab.scene._native", unsendable)]
struct PySceneStage {
    stage: scene_stage::SceneStage,
    /// The deformations and vertices of the last drawing handed over, each kept for the
    /// next while it holds what that one would lay out.
    last_layout: RefCell<EarlierLayout>,
    /// A number no other stage opened in this process has, which each of its drawings carries.
    number: u64,
}

/// How many stages have been opened in this process, which numbers the next.
static STAGES_OPENED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[pymethods]
impl PySceneStage {
    /// Open the scene file at `source` under the override layer `overrides_usda`, writing what the
    /// stage reads from into `scratch_folder`. Raises `ValueError` saying why a file cannot open.
    #[new]
    fn open(source: PathBuf, overrides_usda: &str, scratch_folder: PathBuf) -> PyResult<Self> {
        let stage = scene_stage::SceneStage::open(&source, overrides_usda, &scratch_folder)?;
        Ok(Self {
            stage,
            last_layout: RefCell::default(),
            number: STAGES_OPENED.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        })
    }

    /// Every prim the stage defines as `(path, type_name)`, parents before their children.
    fn prims(&self) -> PyResult<Vec<(String, String)>> {
        Ok(self
            .stage
            .prims()?
            .into_iter()
            .map(|prim| (prim.path, prim.type_name))
            .collect())
    }

    /// The paths of the topmost prims the override layer edits that the stage does not define,
    /// in the stage's order.
    fn overridden_prims_the_scene_lacks(&self) -> PyResult<Vec<String>> {
        Ok(self.stage.overridden_prims_the_scene_lacks()?)
    }

    /// The transform the prim at `prim_path` composes to through its parents at `time_code`,
    /// each transform operation resolved from its time samples there, as a Transform's sixteen
    /// numbers row by row, multiplying a column.
    fn world_transform_at(&self, prim_path: &str, time_code: f64) -> PyResult<Vec<f64>> {
        let world = self.stage.world_transform_of_at(prim_path, time_code)?;
        Ok(world.transpose().0.to_vec())
    }

    /// The first and last time code the transform of the prim at `prim_path` holds a time
    /// sample at, through its own transform operations and its parents', or `None` where its
    /// transform is not time-sampled.
    fn transform_time_span_of(&self, prim_path: &str) -> PyResult<Option<(f64, f64)>> {
        Ok(self.stage.transform_time_span_of(prim_path)?)
    }

    /// When the scene file's own animation starts and ends, as `(start, end)` in seconds on its
    /// time line, or `None` for a file that animates nothing a renderer draws.
    fn animation_span(&self) -> PyResult<Option<(f64, f64)>> {
        Ok(self
            .stage
            .animation_span()?
            .map(|span| (span.start, span.end)))
    }

    /// Set each attribute the animation under the prim `under` moves to its value at `seconds`
    /// on its file's time line, but not those of prims under `but_not_under` or in `driven`,
    /// each `(prim, attribute)`, which a wire drives. `/` plays the scene file's own.
    fn play(
        &self,
        under: &str,
        but_not_under: Vec<String>,
        driven: Vec<(String, String)>,
        seconds: f64,
    ) -> PyResult<()> {
        Ok(self.stage.play(under, &but_not_under, &driven, seconds)?)
    }

    /// Each `(prim, attribute)` the animation played under the prim `under` moves; empty while
    /// none is.
    fn attributes_played_under(&self, under: &str) -> Vec<(String, String)> {
        self.stage.attributes_played_under(under)
    }

    /// Stop playing every animation, so what each moves composes from its file again.
    fn stop_playing(&self) -> PyResult<()> {
        Ok(self.stage.stop_playing()?)
    }

    /// The prim at `prim_path`'s own transform as `(translate, rotate, scale)`, the rotation in
    /// degrees about X, then Y, then Z, or `None` for a prim with no transform of its own.
    fn pose_of(&self, prim_path: &str) -> PyResult<Option<PyPose>> {
        Ok(self.stage.pose_of(prim_path)?.map(|pose| {
            (
                triple(pose.translate),
                triple(pose.rotate),
                triple(pose.scale),
            )
        }))
    }

    /// The blend shape weights the prim at `prim_path` holds, as `(name, weight)`: a glTF
    /// node's targets', an animation's, or one a wire drives on it.
    fn blend_shape_weights_of(&self, prim_path: &str) -> PyResult<Vec<(String, f64)>> {
        Ok(self.stage.blend_shape_weights_of(prim_path)?)
    }

    /// The transform each joint of the skeleton at `prim_path` is posed by relative to its
    /// parent, as `(attribute, numbers)`: the `joint:` attribute a wire poses it through, and
    /// the 16 numbers of its transform row by row, multiplying a column.
    fn joint_poses_of(&self, prim_path: &str) -> PyResult<Vec<(String, [f64; 16])>> {
        Ok(self.stage.joint_poses_of(prim_path)?)
    }

    /// The path of the Preview Surface shader the prim at `prim_path` is bound to, whose
    /// `inputs:` attributes its material inputs are, or `None` for a prim bound to none.
    fn bound_surface_of(&self, prim_path: &str) -> PyResult<Option<String>> {
        Ok(self.stage.bound_surface_of(prim_path)?)
    }

    /// Where the prim at `prim_path` has its own origin in the stage's space, and where its own
    /// X, Y and Z go there, each as long as its transform scales it, as `(pivot, (x, y, z))`;
    /// `None` for a prim with no transform of its own or one the stage does not define. Raises
    /// `ValueError` saying why the stage cannot read the prim's transform.
    fn pivot_and_axes_of(&self, prim_path: &str) -> PyResult<Option<PyPivotAndAxes>> {
        Ok(self.stage.pivot_and_axes_of(prim_path)?.map(|placed| {
            let [x, y, z] = placed.axes.map(tuple_of);
            (tuple_of(placed.pivot), (x, y, z))
        }))
    }

    /// The box the meshes at and under the prim at `prim_path` fill at rest, in that prim's own
    /// space before its transform sizes and places it, as `(lowest, highest)`, or `None` where it
    /// draws none. Meshes inside an instance, and those not drawn, are left out. Raises
    /// `ValueError` for a prim the stage does not define.
    fn own_box_of(&self, prim_path: &str) -> PyResult<Option<PyBounds>> {
        Ok(self.stage.own_box_of(prim_path)?.map(py_bounds))
    }

    /// Author the parts of the prim at `prim_path`'s pose given, in the override layer, keeping
    /// the others. Raises `ValueError` for a prim the stage does not hold or one with no
    /// transform of its own.
    #[pyo3(signature = (prim_path, translate=None, rotate=None, scale=None))]
    fn set_pose(
        &self,
        prim_path: &str,
        translate: Option<PyTriple>,
        rotate: Option<PyTriple>,
        scale: Option<PyTriple>,
    ) -> PyResult<()> {
        let array = |(x, y, z): PyTriple| [x, y, z];
        Ok(self.stage.set_pose(
            prim_path,
            scene_stage::PoseEdit {
                translate: translate.map(array),
                rotate: rotate.map(array),
                scale: scale.map(array),
            },
        )?)
    }

    /// The Preview Surface inputs a person edits of the material the prim at `prim_path` is
    /// bound to, as `(name, value, texture)`: a number or `(r, g, b)` with no texture, or no
    /// value and the file of the texture that feeds it. `None` for a prim bound to no Preview
    /// Surface.
    fn material_inputs_of<'py>(
        &self,
        python: Python<'py>,
        prim_path: &str,
    ) -> PyResult<Option<Vec<PyMaterialInput<'py>>>> {
        let Some(inputs) = self.stage.material_inputs_of(prim_path)? else {
            return Ok(None);
        };
        inputs
            .into_iter()
            .map(|(name, value)| {
                Ok(match value {
                    MaterialInputValue::Value(MaterialValue::Number(number)) => {
                        (name, Some(number.into_pyobject(python)?.into_any()), None)
                    }
                    MaterialInputValue::Value(MaterialValue::Color(color)) => (
                        name,
                        Some(triple(color).into_pyobject(python)?.into_any()),
                        None,
                    ),
                    MaterialInputValue::Texture(file) => (name, None, Some(file)),
                })
            })
            .collect::<PyResult<_>>()
            .map(Some)
    }

    /// Author the material input `input` of the Preview Surface the prim at `prim_path` is
    /// bound to as `value`, a number or `(r, g, b)`, in the override layer. Raises `ValueError`
    /// for an input that is not edited, a value of the wrong shape, a prim bound to no Preview
    /// Surface, or an input a texture feeds.
    fn set_material_input(
        &self,
        prim_path: &str,
        input: &str,
        value: &Bound<'_, PyAny>,
    ) -> PyResult<()> {
        let value = if let Ok((r, g, b)) = value.extract::<PyTriple>() {
            MaterialValue::Color([r, g, b])
        } else {
            MaterialValue::Number(value.extract::<f64>()?)
        };
        Ok(self.stage.set_material_input(prim_path, input, value)?)
    }

    /// The MaterialX document the material prim at `material_path` draws through, as `(document,
    /// material name or None)`, or `None` for a prim that names none.
    fn materialx_source_of(
        &self,
        material_path: &str,
    ) -> PyResult<Option<(String, Option<String>)>> {
        Ok(self
            .stage
            .materialx_source_of(material_path)?
            .map(|source| (source.document, source.material)))
    }

    /// The path of the material the prim at `prim_path` is drawn with, or `None` for a prim bound
    /// to none the stage holds.
    fn bound_material_of(&self, prim_path: &str) -> PyResult<Option<String>> {
        Ok(self.stage.bound_material_of(prim_path)?)
    }

    /// Each value the material prim at `material_path` gives an input of its document, as
    /// `(input, numbers)`, the input named by its node and its own name with `:` between them.
    fn given_materialx_values_of(&self, material_path: &str) -> PyResult<Vec<(String, Vec<f64>)>> {
        Ok(named_numbers(
            self.stage.given_materialx_values_of(material_path)?,
        ))
    }

    /// Give `input` of the document the material prim at `material_path` draws through the value
    /// `numbers`, one to four of them, in the override layer. Raises `ValueError` for a prim that
    /// draws through no document.
    fn give_a_materialx_value(
        &self,
        material_path: &str,
        input: &str,
        numbers: Vec<f64>,
    ) -> PyResult<()> {
        Ok(self
            .stage
            .give_a_materialx_value(material_path, input, &numbers)?)
    }

    /// Drive the prim at `prim_path`'s `attribute` to `value` in the wired layer, which is never
    /// saved: a number, or a transform's 16 numbers, row by row, which drive a `matrix4d`.
    /// Raises `ValueError` for a prim the stage does not hold or an attribute of a type the
    /// value does not drive.
    fn drive(&self, prim_path: &str, attribute: &str, value: &Bound<'_, PyAny>) -> PyResult<()> {
        let value = match value.extract::<f64>() {
            Ok(number) => scene_stage::WiredValue::Number(number),
            Err(_) => {
                let numbers: Vec<f64> = value.extract()?;
                scene_stage::WiredValue::Transform(numbers.try_into().map_err(
                    |numbers: Vec<f64>| {
                        PyValueError::new_err(format!(
                            "a transform holds 16 numbers, not {}",
                            numbers.len()
                        ))
                    },
                )?)
            }
        };
        Ok(self.stage.drive(prim_path, attribute, value)?)
    }

    /// Stop driving the prim at `prim_path`'s `attribute`, so it takes its own value again.
    fn stop_driving(&self, prim_path: &str, attribute: &str) -> PyResult<()> {
        Ok(self.stage.stop_driving(prim_path, attribute)?)
    }

    /// The composed value of the prim at `prim_path`'s `attribute` as a wire drives it: a
    /// number, a tuple for an attribute of several components, or `None`.
    fn driven_value_of<'py>(
        &self,
        python: Python<'py>,
        prim_path: &str,
        attribute: &str,
    ) -> PyResult<Option<Bound<'py, PyAny>>> {
        (self.stage.driven_value_of(prim_path, attribute)?)
            .map(|value| driven_value_to_python(python, value))
            .transpose()
    }

    /// The override layer, every edit made to the stage, as USDA text.
    fn overrides_usda(&self) -> PyResult<String> {
        Ok(self.stage.overrides_usda()?)
    }

    /// Replace the override layer with `overrides_usda` without reading the scene file again.
    /// Raises `ValueError` for a broken layer, and the stage keeps the one it had.
    fn replace_overrides(&self, overrides_usda: &str) -> PyResult<()> {
        Ok(self.stage.replace_overrides(overrides_usda)?)
    }

    /// Each `(prim, attribute)` that places a prim `overrides_usda` has otherwise than the override
    /// layer the stage holds, where that is all it changes of the stage, or `None` where anything
    /// else may change, as for a broken layer.
    fn prims_alone_moved_by_overrides(
        &self,
        overrides_usda: &str,
    ) -> PyResult<Option<Vec<(String, String)>>> {
        Ok(self.stage.prims_alone_moved_by_overrides(overrides_usda)?)
    }

    /// Replace the objects nodes down the scene wire added with `objects`, each `(name, shape
    /// file, placement as a `Transform`'s 16 numbers or `None`, visible, part or `None`,
    /// instanced)`, an instanced one drawn as copies in draws of their own: each
    /// with no part a prim under `/Added` referencing its file, at the origin with no
    /// placement, and each naming a part the object already in the scene it drives instead,
    /// stronger than an edit, its placement kept with none. Raises `ValueError` for a shape
    /// that does not open, or a part the scene defines no prim at or that an added object is.
    /// Hands back the path of the prim of each object with no part, in order.
    fn replace_added(&self, objects: Vec<PackedAddedObject>) -> PyResult<Vec<String>> {
        let rows = scene_stage_layers::rows_of;
        let (mut added, mut parts) = (Vec::new(), Vec::new());
        for (name, shape, placement, visible, part, instanced, material) in objects {
            match part {
                None => added.push(scene_stage_layers::AddedObject {
                    name,
                    shape,
                    placement: rows(placement.unwrap_or(IDENTITY_NUMBERS)),
                    visible,
                    instanced,
                    material,
                }),
                Some(path) => parts.push(scene_stage_layers::DrivenPart {
                    path,
                    placement: placement.map(rows),
                    visible,
                    material,
                }),
            }
        }
        Ok(self.stage.replace_added(&added, &parts)?)
    }

    /// Replace the lights Light nodes down the scene wire added with `lights`, each an
    /// `AddedLight` and a prim under `/AddedLights`. Raises `ValueError` for a kind that is not a
    /// light's or a number that is not finite, and the stage keeps the lights it had.
    /// Hands back the path of each light's prim, in order.
    fn replace_added_lights(
        &self,
        lights: Vec<scene_stage_layers::AddedLight>,
    ) -> PyResult<Vec<String>> {
        Ok(self.stage.replace_added_lights(&lights)?)
    }

    /// Replace the cameras Scene Camera nodes down the scene wire added with `cameras`, each an
    /// `AddedCamera` and a prim under `/AddedCameras`. Raises `ValueError` for a number that is
    /// not finite or a field of view past 180 degrees, and the stage keeps the cameras it had.
    /// Hands back the path of each camera's prim, in order.
    fn replace_added_cameras(
        &self,
        cameras: Vec<scene_stage_layers::AddedCamera>,
    ) -> PyResult<Vec<String>> {
        Ok(self.stage.replace_added_cameras(&cameras)?)
    }

    /// Replace the materials Material nodes down the scene wire handed on with `materials`, each a
    /// `MaterialState` and a prim under `/AddedMaterials`. Raises `ValueError` for a file that is
    /// not there or does not read, or a value no input takes, and the stage keeps the ones it had.
    /// Hands back the path of each one's prim, in order.
    fn replace_added_materials(
        &self,
        materials: Vec<scene_stage_layers::AddedMaterial>,
    ) -> PyResult<Vec<String>> {
        Ok(self.stage.replace_added_materials(&materials)?)
    }

    /// What a renderer draws of the stage, laid out as Scene Render's shaders read it, the materials
    /// drawn alike as one but those at `told_apart`. Raises `ValueError` for more than it draws.
    #[pyo3(signature = (told_apart = Vec::new()))]
    fn drawing_textures(&self, told_apart: Vec<String>) -> PyResult<PyDrawingTextures> {
        let mut drawing = self.stage.drawing()?;
        drawing.take_the_materials_drawn_alike_as_one(&told_apart);
        DrawingTextures::check_it_fits(
            &drawing,
            drawing_textures::MOST_TRIANGLES,
            drawing_textures::LONGEST_DATA_TEXTURE,
        )?;
        let textures = DrawingTextures::of(&drawing, self.last_layout.take());
        self.last_layout.replace(textures.earlier_layout());
        Ok(PyDrawingTextures {
            textures,
            records_read: PyOnceLock::new(),
            unreadable_textures: std::mem::take(&mut drawing.unreadable_textures),
            left_out_of_instances: drawing.left_out_of_instances,
            stage_number: self.number,
        })
    }

    /// `earlier`, this stage's last drawing, with each mesh, light and camera at or under a prim
    /// whose transform operation `driven` names, as `(prim, attribute)`, placed where it stands
    /// now, and each mesh posed and weighed by the joints, the skeletons' animations and the blend
    /// shapes it names, without laying the stage out again. `None` where one of those attributes
    /// does something else, or one of those prims holds something else a drawing reads or a mesh a
    /// move does not place alone, which only `drawing_textures` draws.
    fn drawing_textures_with_moved_prims(
        &self,
        earlier: &PyDrawingTextures,
        driven: Vec<(String, String)>,
    ) -> PyResult<Option<PyDrawingTextures>> {
        if earlier.stage_number != self.number {
            return Ok(None);
        }
        let Some(prims) = self.stage.prims_moved(&driven)? else {
            return Ok(None);
        };
        let Some(textures) = earlier.textures.with_prims_moved(&prims) else {
            return Ok(None);
        };
        self.last_layout.replace(textures.earlier_layout());
        Ok(Some(PyDrawingTextures {
            textures,
            records_read: PyOnceLock::new(),
            unreadable_textures: earlier.unreadable_textures.clone(),
            left_out_of_instances: earlier.left_out_of_instances,
            stage_number: self.number,
        }))
    }
}

/// How long the first animation of the glTF or GLB file at `path` is, in seconds, or `None` for a
/// file with none. Raises `ValueError` for a file that does not read.
#[pyfunction]
fn gltf_animation_length(path: PathBuf) -> PyResult<Option<f64>> {
    Ok(gltf_scene_layer::animation_length_of_the_gltf_scene(&path)?)
}

/// An object a node down the scene wire adds, as `SceneState` packs it: its name, its file, its
/// placement as a `Transform`'s 16 numbers, whether it is drawn, the part it drives, whether it
/// is drawn as many copies, and the path of the material it is drawn with in place of its own.
type PackedAddedObject = (
    String,
    PathBuf,
    Option<[f64; 16]>,
    bool,
    Option<String>,
    bool,
    Option<String>,
);

/// A `Transform`'s 16 numbers when it moves nothing.
const IDENTITY_NUMBERS: [f64; 16] = [
    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
];

/// A stage's drawing as the vertices and textures the Scene Render node's shaders read: the
/// vertices, the records and the images.
#[pyclass(name = "DrawingTextures", module = "tatolab.scene._native", frozen)]
struct PyDrawingTextures {
    textures: DrawingTextures,
    /// The records texture's texels, once they were read.
    records_read: PyOnceLock<Py<PyBytes>>,
    unreadable_textures: Vec<scene_drawing::UnreadableTexture>,
    left_out_of_instances: scene_drawing::LeftOutOfInstances,
    stage_number: u64,
}

impl PyDrawingTextures {
    /// Image `index` of the drawing's images, or the `IndexError` naming how many there are.
    fn image_at(&self, index: usize) -> PyResult<&scene_drawing::DrawnTexture> {
        self.textures.images.get(index).ok_or_else(|| {
            pyo3::exceptions::PyIndexError::new_err(format!(
                "the drawing reads {} images, so it has no image {index}",
                self.textures.images.len()
            ))
        })
    }
}

#[pymethods]
impl PyDrawingTextures {
    /// How many texels wide the records texture is.
    #[classattr]
    const DATA_TEXTURE_WIDTH: usize = DATA_TEXTURE_WIDTH;

    /// How many floats a corner takes in the vertices.
    #[classattr]
    const FLOATS_PER_CORNER: usize = drawing_textures::FLOATS_PER_CORNER;

    /// How many texels a mesh, a material input, a material and a light take, as the shaders
    /// read them.
    #[classattr]
    const TEXELS_PER_MESH: usize = drawing_textures::TEXELS_PER_MESH;
    /// The kinds of grid a mesh record names: a camera background, spread over the picture
    /// behind everything, a head occluder, which hides what is behind it and is not seen, and the
    /// grid of a live face, which the vertex stage lays over the face points and hides as one.
    #[classattr]
    const GRID_KIND_BACKGROUND: usize = drawing_textures::GRID_KIND_BACKGROUND;
    #[classattr]
    const GRID_KIND_OCCLUDER: usize = drawing_textures::GRID_KIND_OCCLUDER;
    #[classattr]
    const GRID_KIND_FACE: usize = drawing_textures::GRID_KIND_FACE;
    /// How many cells a face's grid has along each side.
    #[classattr]
    const FACE_GRID_CELLS: usize = drawing_textures::FACE_GRID_CELLS;
    #[classattr]
    const TEXELS_PER_MATERIAL_INPUT: usize = drawing_textures::TEXELS_PER_MATERIAL_INPUT;
    #[classattr]
    const READ_AT_THE_FIRST_SET: f32 = drawing_textures::READ_AT_THE_FIRST_SET;
    #[classattr]
    const READ_AT_THE_SECOND_SET: f32 = drawing_textures::READ_AT_THE_SECOND_SET;
    #[classattr]
    const TEXELS_PER_MATERIAL: usize = drawing_textures::TEXELS_PER_MATERIAL;
    #[classattr]
    const TEXELS_PER_LIGHT: usize = drawing_textures::TEXELS_PER_LIGHT;
    #[classattr]
    const TEXELS_PER_BLEND_SHAPE_POINT: usize = drawing_textures::TEXELS_PER_BLEND_SHAPE_POINT;
    #[classattr]
    const TEXELS_PER_SKINNED_POINT: usize = drawing_textures::TEXELS_PER_SKINNED_POINT;
    #[classattr]
    const TEXELS_PER_JOINT: usize = drawing_textures::TEXELS_PER_JOINT;
    /// The most triangles a Scene Render draws.
    #[classattr]
    const MOST_TRIANGLES: usize = drawing_textures::MOST_TRIANGLES;
    /// The most images the shaders read: the length of the array of textures they declare.
    #[classattr]
    const MOST_IMAGES: usize = drawing_textures::MOST_IMAGES;

    /// Every corner's `FLOATS_PER_CORNER` little-endian floats, corner by corner, as the
    /// vertex buffer holds them.
    #[getter]
    fn vertices<'py>(&self, python: Python<'py>) -> PyResult<Bound<'py, PyBytes>> {
        float_bytes(python, &self.textures.vertices.floats)
    }

    /// The vertex each corner is drawn as, a `uint32` each by the corner's index: the first corner
    /// that holds all a draw reads of it. After them those of the simpler meshes.
    #[getter]
    fn vertex_of_each_corner<'py>(&self, python: Python<'py>) -> PyResult<Bound<'py, PyBytes>> {
        vertices_of_all_corners(python, &self.textures)
    }

    /// A number no other vertices have, the same as the drawing before's when this drawing kept
    /// its vertices, so a reader that uploaded those need not upload them again.
    #[getter]
    fn vertices_generation(&self) -> u64 {
        self.textures.vertices.generation
    }

    /// The prim path of every camera card, in the order the drawing numbers them from 1.
    #[getter]
    fn card_paths(&self) -> Vec<String> {
        self.textures.card_paths.clone()
    }

    /// How many corners there are to draw, three to a triangle.
    #[getter]
    fn corner_count(&self) -> usize {
        self.textures.corner_count
    }

    /// The corners of every card shadow's caster, laid out together, as `(first_corner,
    /// corner_count)`: `(0, 0)` where no card casts a shadow.
    #[getter]
    fn card_shadow_casters(&self) -> (usize, usize) {
        let casters = &self.textures.card_shadow_casters;
        (casters.start, casters.len())
    }

    /// Each object drawn as many copies, as `(prim path, first_corner, corner_count)`, its
    /// meshes' corners laid out together, in the order `replace_added` named them.
    #[getter]
    fn instanced(&self) -> Vec<(String, usize, usize)> {
        self.textures.instanced_corners()
    }

    /// The box each of `instanced` fills, as `bounds` gives one, or `None` for one of no corners.
    #[getter]
    fn instanced_boxes(&self) -> Vec<Option<PyBounds>> {
        let boxes = self.textures.instanced_boxes().into_iter();
        boxes.map(|filled| filled.map(py_bounds)).collect()
    }

    /// Each part of a mesh that glows, as `floats_of_the_glowing_parts` lays it out.
    #[getter]
    fn glowing_parts<'py>(&self, python: Python<'py>) -> PyResult<Bound<'py, PyBytes>> {
        float_bytes(python, &self.textures.floats_of_the_glowing_parts())
    }

    /// Each mesh laid out, in order, as four arrays: its first corner, a `uint32`; whether a
    /// draw of the scene shows it in its box alone, 0, anywhere, 1, or nowhere, 2, a byte; the
    /// box's middle and half its widths, six `float64`; and the number of the pose its skin and
    /// blend shapes hold it in, a `uint64`, 0 for a mesh with neither. Then each simpler mesh, four
    /// `float64`: the first corner of the mesh it stands for, where its own corners are in
    /// `vertex_of_each_corner` and how many, and how far off it lies, as a share of half the
    /// diagonal of its box; those of one mesh after each other, the finest first.
    #[getter]
    fn meshes_shown<'py>(&self, python: Python<'py>) -> [Bound<'py, PyBytes>; 5] {
        meshes_shown_bytes(python, &self.textures)
    }

    /// Each see-through mesh's corners and where it stands, in the order they are laid out:
    /// `(first_corner, corner_count, (x, y, z))`, so a draw can lay them farthest first.
    #[getter]
    fn see_through(&self) -> Vec<(usize, usize, (f64, f64, f64))> {
        self.textures
            .see_through
            .iter()
            .map(|corners| {
                let [x, y, z] = corners.middle;
                (corners.first_corner, corners.corner_count, (x, y, z))
            })
            .collect()
    }

    /// Each material drawn through a MaterialX document of its own, as a dictionary of its index,
    /// path, document, images, the values the stage gives it and the corners of the meshes bound to
    /// it, as `preview_surface_rows::materialx_row` lays it out.
    #[getter]
    fn materialx_materials<'py>(&self, python: Python<'py>) -> PyResult<Vec<Bound<'py, PyDict>>> {
        self.textures
            .materialx_corners
            .iter()
            .map(|corners| preview_surface_rows::materialx_row(python, corners))
            .collect()
    }

    /// Each Preview Surface drawn through MaterialX's own `UsdPreviewSurface`, as a dictionary of
    /// its index, path, inputs as they compose now and the corners of the meshes bound to it, as
    /// `preview_surface_rows::preview_surface_row` lays it out.
    #[getter]
    fn preview_surface_materials<'py>(
        &self,
        python: Python<'py>,
    ) -> PyResult<Vec<Bound<'py, PyDict>>> {
        self.textures
            .preview_surface_corners
            .iter()
            .map(|corners| preview_surface_rows::preview_surface_row(python, corners))
            .collect()
    }

    /// The records texture's texels, four little-endian floats each, row by row.
    #[getter]
    fn records<'py>(&self, python: Python<'py>) -> PyResult<Bound<'py, PyBytes>> {
        // Several readers take them for each picture of a scene that moves.
        let read = || float_bytes(python, &self.textures.records.texels).map(Bound::unbind);
        Ok(self
            .records_read
            .get_or_try_init(python, read)?
            .bind(python)
            .clone())
    }

    #[getter]
    fn record_rows(&self) -> usize {
        self.textures.records.rows
    }

    /// The deformations texture's texels, four little-endian floats each, row by row: every
    /// blend shape's offset of each point and of its normal, then every skinned point's joints and
    /// their weights.
    #[getter]
    fn deformations<'py>(&self, python: Python<'py>) -> PyResult<Bound<'py, PyBytes>> {
        float_bytes(python, &self.textures.deformations.texture.texels)
    }

    #[getter]
    fn deformation_rows(&self) -> usize {
        self.textures.deformations.texture.rows
    }

    /// A number no other deformations texture has, the same as the drawing before's when this
    /// drawing kept its blend shapes and skins, so a reader that uploaded that one need not upload it
    /// again.
    #[getter]
    fn deformations_generation(&self) -> u64 {
        self.textures.deformations.generation
    }

    #[getter]
    fn first_material_texel(&self) -> usize {
        self.textures.first_material_texel
    }

    #[getter]
    fn first_light_texel(&self) -> usize {
        self.textures.first_light_texel
    }

    /// The path and kind of each light the records texture holds, by its index.
    #[getter]
    fn lights(&self) -> Vec<(String, &'static str)> {
        self.textures.lights.clone()
    }

    /// A number no other opened stage has, the same for every drawing of one stage: an image
    /// uploaded for a drawing of this stage holds what the same path does in another of its
    /// drawings, and not in a drawing of another stage, which decodes its files afresh.
    #[getter]
    fn stage_number(&self) -> u64 {
        self.stage_number
    }

    /// The path of every image a material or a light reads, by the index its records name.
    #[getter]
    fn image_paths(&self) -> Vec<String> {
        self.textures
            .images
            .iter()
            .map(|image| image.path.clone())
            .collect()
    }

    /// The images each material's record names, by its index, then those the lights' name.
    #[getter]
    fn images_read(&self) -> (Vec<Vec<usize>>, Vec<usize>) {
        self.textures.images_read.indices()
    }

    /// The images saying what shape the surfaces are, all that a draw of their shadows reads.
    #[getter]
    fn images_of_the_shapes(&self) -> Vec<usize> {
        self.textures.images_read.by_shapes.clone()
    }

    /// Image `index` of `image_paths` as `(width, height, format)`, its format `rgba8_unorm`
    /// or `rgba16_float`. Raises `IndexError` for an index past the images.
    fn image(&self, index: usize) -> PyResult<(u32, u32, &'static str)> {
        let image = self.image_at(index)?;
        Ok((image.width, image.height, image.texels.format_name()))
    }

    /// Image `index`'s texels, row by row from the top, in the format `image` names, a float's
    /// little-endian. Raises `IndexError` for an index past the images.
    fn image_texels<'py>(
        &self,
        python: Python<'py>,
        index: usize,
    ) -> PyResult<Bound<'py, PyBytes>> {
        Ok(texels_as_bytes(python, &self.image_at(index)?.texels))
    }

    /// The latitude-longitude image a dome light lights the scene from, or `None` for a stage
    /// with none: `(path, width, height, format, into_the_image)`, its format `rgba8_unorm`,
    /// sRGB-encoded, or `rgba16_float`, and `into_the_image` the nine numbers, row by row, of
    /// the matrix taking a direction in the stage's space into the image's frame, OpenEXR's:
    /// +Y its top row, +Z the middle of its image and +X a quarter of the way across.
    #[getter]
    #[allow(
        clippy::type_complexity,
        reason = "one tuple a Python caller unpacks, as `see_through` hands its own"
    )]
    fn environment(&self) -> Option<(String, u32, u32, &'static str, Vec<f32>)> {
        self.textures.environment.as_ref().map(|environment| {
            let texture = &environment.texture;
            (
                texture.path.clone(),
                texture.width,
                texture.height,
                texture.texels.format_name(),
                environment.into_the_image.concat(),
            )
        })
    }

    /// The light the environment's dome sends where its image is white, its color times its
    /// intensity, as red, green and blue; `None` for a stage with no environment.
    #[getter]
    fn environment_radiance(&self) -> Option<(f32, f32, f32)> {
        self.textures
            .environment
            .as_ref()
            .map(|environment| environment.radiance.into())
    }

    /// The environment's texels, row by row from the top, in the format `environment` names, a
    /// float's little-endian; empty for a stage with none.
    fn environment_texels<'py>(&self, python: Python<'py>) -> Bound<'py, PyBytes> {
        let Some(environment) = &self.textures.environment else {
            return PyBytes::new(python, &[]);
        };
        texels_as_bytes(python, &environment.texture.texels)
    }

    /// Whether the stage's up axis is Z rather than Y.
    #[getter]
    fn z_up(&self) -> bool {
        self.textures.up_axis == scene_drawing::UpAxis::Z
    }

    /// Every texture a material reads that could not be read or decoded, as `(path, reason)`.
    #[getter]
    fn unreadable_textures(&self) -> Vec<(String, String)> {
        self.unreadable_textures
            .iter()
            .map(|unreadable| (unreadable.path.clone(), unreadable.reason.clone()))
            .collect()
    }

    /// The meshes inside the stage's instances that are not drawn, as the scene has more than
    /// `MOST_TRIANGLES`, as `(meshes, triangles)`.
    #[getter]
    fn left_out_of_instances(&self) -> (usize, usize) {
        let left_out = self.left_out_of_instances;
        (left_out.meshes, left_out.triangles)
    }

    /// The box the stage's meshes fill, as `(lowest, highest)`, or `None` for a stage with
    /// nothing to draw.
    #[getter]
    fn bounds(&self) -> Option<PyBounds> {
        self.textures.bounds.map(py_bounds)
    }

    /// Where each mesh the bounds take in stands, as four little-endian float32s: the middle of
    /// its box in the stage's space, and half the box's diagonal.
    #[getter]
    fn mesh_spheres<'py>(&self, python: Python<'py>) -> Bound<'py, PyBytes> {
        let spheres: Vec<u8> = (self.textures.mesh_spheres())
            .flatten()
            .flat_map(f32::to_le_bytes)
            .collect();
        PyBytes::new(python, &spheres)
    }

    /// What a picture `width` by `height` pixels looks through, as `(clip_columns, eye,
    /// forward, near, far, orthographic)`: the sixteen numbers of the four columns that take a
    /// point to Vulkan's clip space, where the camera is, which way it looks, the depths it
    /// draws between and whether it is orthographic. A stage without a camera is framed around
    /// `framed`, a `bounds` of an earlier drawing, or around its own bounds without one.
    ///
    /// `camera` is the path of the camera to look through, the stage's first for `None` and for
    /// one the stage does not have. `camera_world`, a Transform's sixteen numbers row by row,
    /// places it there in place of where the drawing found it, with the same lens: the camera
    /// at another time code. A stage without a camera ignores it. `copies`, the box the copies of
    /// its instanced objects fill together, is drawn whole too, as `bounds` leaves them out.
    #[pyo3(signature = (width, height, framed=None, camera_world=None, camera=None, copies=None))]
    fn view(
        &self,
        width: u32,
        height: u32,
        framed: Option<PyBounds>,
        camera_world: Option<[f64; 16]>,
        camera: Option<&str>,
        copies: Option<PyBounds>,
    ) -> PyDrawingView {
        // A Transform multiplies a column; a `Mat4d` takes a row vector on its left.
        let camera_world = camera_world.map(|numbers| gf::Mat4d(numbers).transpose());
        py_drawing_view(&drawing_textures::drawing_view(
            &self.textures,
            width,
            height,
            framed.map(range_of),
            camera_world,
            camera,
            copies.map(range_of),
        ))
    }

    /// Every camera of the stage, in prim order, as `(path, half_width, half_height, orthographic,
    /// opening, focus_distance)`: half of what a picture `width` by `height` pixels shows through it,
    /// at a distance of one from a perspective camera and at any from an orthographic one, and its lens.
    fn cameras(&self, width: u32, height: u32) -> Vec<PyCameraRow> {
        let seen_through = self.textures.cameras_seen_through(width, height);
        seen_through.into_iter().map(camera_row).collect()
    }

    /// What an editor view `width` by `height` pixels looks through: the view camera whose world
    /// transform is `camera`, a Transform's sixteen numbers row by row, and whose vertical field
    /// of view is `field_of_view` degrees. Handed back as `(view, view_matrix,
    /// projection_matrix)`: `view` as `view` hands it back, and the two matrices as sixteen
    /// numbers row by row, each multiplying a column, that take a point from the stage's space
    /// to the camera's and from there to Vulkan's clip space.
    #[pyo3(signature = (width, height, camera, field_of_view, copies=None))]
    fn editor_view(
        &self,
        width: u32,
        height: u32,
        camera: [f64; 16],
        field_of_view: f64,
        copies: Option<PyBounds>,
    ) -> (PyDrawingView, Vec<f64>, Vec<f64>) {
        let view = self.editor_drawing_view(width, height, camera, field_of_view, copies);
        (
            py_drawing_view(&view),
            view.view.transpose().0.to_vec(),
            view.projection.transpose().0.to_vec(),
        )
    }

    /// The path of the mesh whose corners name `index`, as the pick pass draws `index + 1`, or
    /// of the instance that places it for a mesh inside one, which is what an edit moves; `None`
    /// for an index no mesh has.
    fn path_of_mesh(&self, index: usize) -> Option<String> {
        let path = self.textures.mesh_paths.get(index)?;
        let instances = &self.textures.instance_of_mesh;
        Some(instances.get(path).unwrap_or(path).clone())
    }
}

impl PyDrawingTextures {
    fn editor_drawing_view(
        &self,
        width: u32,
        height: u32,
        camera: [f64; 16],
        field_of_view: f64,
        copies: Option<PyBounds>,
    ) -> DrawingView {
        // A Transform multiplies a column; a `Mat4d` takes a row vector on its left.
        let world = gf::Mat4d(camera).transpose();
        drawing_textures::editor_drawing_view(
            &self.textures,
            width,
            height,
            &ViewCamera {
                world,
                vertical_field_of_view_degrees: field_of_view,
            },
            copies.map(range_of),
        )
    }
}

/// Each Preview Surface input a Scene edits by a prim bound to it, as `(name, how many numbers)`.
#[pyfunction]
fn editable_material_inputs() -> Vec<(&'static str, usize)> {
    scene_drawing::EDITABLE_INPUTS
        .map(|input| (input.name(), input.arity()))
        .to_vec()
}

/// The default prim the USD file at `path` names, which a Model adds of it, or `None` where it
/// names none. Raises `ValueError` for a file that does not read.
#[pyfunction]
fn default_prim_of(path: PathBuf) -> PyResult<Option<String>> {
    Ok(scene_stage_layers::default_prim_of(&path)?)
}

#[pymodule]
fn _native(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_function(wrap_pyfunction!(editable_material_inputs, module)?)?;
    module.add_function(wrap_pyfunction!(default_prim_of, module)?)?;
    module.add_function(wrap_pyfunction!(gltf_animation_length, module)?)?;
    module.add(
        "BLEND_SHAPE_WEIGHT_NAMESPACE",
        gltf_scene_layer::BLEND_SHAPE_WEIGHT_NAMESPACE,
    )?;
    module.add("JOINT_POSE_NAMESPACE", scene_drawing::JOINT_POSE_NAMESPACE)?;
    bytes_handed_to_python::add_to(module)?;
    sounds_for_python::add_to(module)?;
    module.add_class::<PySceneStage>()?;
    module.add_class::<PyDrawingTextures>()?;
    Ok(())
}
