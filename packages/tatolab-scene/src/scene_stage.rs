// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One Scene node's USD stage: the scene file as the root layer, under an override layer that
//! holds every edit, so the file itself is never written, under the wired layer, which holds the
//! values the node's wires drive its prims' attributes with and is never saved. Both live in the
//! stage's session layer stack, the strongest layers a stage has, which USD keeps apart from the
//! root layer so that edits never reach the file a stage was opened from: the wired layer is the
//! session layer and the override layer its one sublayer.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use openusd::{gf, sdf, tf, usd, vt};

use crate::gltf_scene_layer::{BLEND_SHAPE_WEIGHT_NAMESPACE, usda_of_the_gltf_scene};
use crate::scene_drawing::prim_pose::{self, COMMON_OPS, OpOrder, TRANSLATE_OP};
use crate::scene_drawing::{
    BoundGeometry, DecodedTextures, EDITABLE_INPUTS, EditableInput, HEAD_TRANSFORM,
    JOINT_POSE_NAMESPACE, PivotAndAxes, RESET_XFORM_STACK, SceneDrawing, XFORM_OP_ORDER,
    blend_shape_weights_of, bound_preview_surface, drawing_of_the_stage, joint_poses_of,
    texture_feeding, transform_time_span, world_transform, world_transform_at,
};
use crate::scene_refusal::SceneRefusal;
use crate::scene_stage_layers::{
    ADDED_LAYER_FILE_NAME, AN_EMPTY_ADDED_LAYER, AN_EMPTY_SCENE, AddedObject,
    EMPTY_SCENE_FILE_NAME, GLTF_SCENE_LAYER_FILE_NAME, OVERRIDE_LAYER_FILE_NAME, layer_path,
    refuse_an_unreadable_override_layer, usda_of_the_added_objects, written_into,
};

pub use crate::scene_drawing::prim_pose::PrimPose;

/// The wired layer's file in the stage's scratch folder: the session layer, over the override
/// layer.
const WIRED_LAYER_FILE_NAME: &str = "wired.usda";

/// What the wired layer holds as it opens: the override layer beneath it, then the added
/// layer, and no opinions.
fn a_wired_layer_over_the_override_layer() -> String {
    format!(
        "#usda 1.0\n(\n    subLayers = [\n        @./{OVERRIDE_LAYER_FILE_NAME}@,\n        @./{ADDED_LAYER_FILE_NAME}@\n    ]\n)\n"
    )
}

/// Where a replacing override layer is written and checked before it takes the override
/// layer's place.
const REPLACING_OVERRIDE_LAYER_FILE_NAME: &str = "overrides-replacing.usda";

/// What an empty override layer holds: a USDA header and no opinions.
const AN_EMPTY_OVERRIDE_LAYER: &str = "#usda 1.0\n";

/// The file kinds a Scene node opens, by extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SceneFileKind {
    /// `.usd`, `.usda`, `.usdc` or `.usdz`, which the stage opens as it is.
    Usd,
    /// `.gltf` or `.glb`, read into a USD layer first.
    Gltf,
}

impl SceneFileKind {
    /// The kind of the scene file at `path`, by its extension.
    pub fn of_the_file(path: &Path) -> Result<Self, SceneRefusal> {
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        match extension.as_str() {
            "usd" | "usda" | "usdc" | "usdz" => Ok(Self::Usd),
            "gltf" | "glb" => Ok(Self::Gltf),
            _ => Err(SceneRefusal::NotASceneFile {
                path: path.to_path_buf(),
            }),
        }
    }
}

/// One prim of a stage: where it is and what it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScenePrim {
    /// Its path, such as `/World/Chair`.
    pub path: String,
    /// Its schema type, such as `Xform` or `Mesh`; empty for a typeless prim.
    pub type_name: String,
}

/// A composed USD stage over one scene file, editable through its override layer.
pub struct SceneStage {
    stage: usd::Stage,
    /// The override layer's identifier in the stage's layer stack.
    override_layer: String,
    /// The override layer's file, which a replaced override layer is written over.
    override_layer_file: PathBuf,
    /// The USD layer each glTF or GLB file added as an object was read into, by its file.
    added_gltf_layers: RefCell<std::collections::HashMap<PathBuf, PathBuf>>,
    /// Each added object's prim and file, as the added layer last held them.
    added_prims: RefCell<Vec<(String, PathBuf)>>,
    /// The textures the stage's drawings have decoded, kept while it is open.
    decoded_textures: RefCell<DecodedTextures>,
    /// A number no other stage's geometry has, which a new one replaces whenever an edit or a
    /// wire may change a mesh's points, blend shapes or skin.
    geometry_generation: Cell<u64>,
    /// Each mesh's triangles, blend shapes and skin as its geometry at `geometry_generation`
    /// binds them.
    bound_geometry: RefCell<BoundGeometry>,
}

/// How many geometry generations every stage has taken, which numbers the next.
static GEOMETRY_GENERATIONS: AtomicU64 = AtomicU64::new(0);

fn a_new_geometry_generation() -> u64 {
    GEOMETRY_GENERATIONS.fetch_add(1, Ordering::Relaxed)
}

/// Whether a wire on `attribute` leaves every mesh's points, blend shapes and skin as they are:
/// a blend shape's weight, a joint's pose, a transform operation, a material input or a face
/// anchor's head transform, which a wire drives every frame. Any other may change them.
fn leaves_the_geometry_as_it_is(attribute: &str) -> bool {
    [
        BLEND_SHAPE_WEIGHT_NAMESPACE,
        JOINT_POSE_NAMESPACE,
        "xformOp",
        "inputs",
    ]
    .iter()
    .any(|namespace| {
        attribute
            .strip_prefix(namespace)
            .is_some_and(|rest| rest.starts_with(':'))
    }) || attribute == HEAD_TRANSFORM
}

/// What an edit sets of a prim's pose: each part it names, the others kept as they compose.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PoseEdit {
    pub translate: Option<[f64; 3]>,
    /// Degrees about X, then Y, then Z.
    pub rotate: Option<[f64; 3]>,
    pub scale: Option<[f64; 3]>,
}

/// A value a material input holds, or an edit sets it to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MaterialValue {
    Number(f64),
    Color([f64; 3]),
}

/// One Preview Surface input of the material a prim is bound to, as a person sees it.
#[derive(Debug, Clone, PartialEq)]
pub enum MaterialInputValue {
    Value(MaterialValue),
    /// A texture read feeds the input, from this file as its layer names it.
    Texture(String),
}

/// A value a wire drives a prim's attribute to, as the attribute composes it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DrivenValue {
    /// A scalar attribute: `float`, `double`, `int` or `bool`.
    Number(f64),
    /// A three-component attribute, such as a `color3f`, or the first element of an array of
    /// them, such as `primvars:displayColor`.
    Triple([f64; 3]),
    /// A `matrix4d`, as the transform that drives it: 16 numbers row by row, multiplying a
    /// column, so the fourth of each of the first three rows is the translation.
    Transform([f64; 16]),
}

/// What a wire drives an attribute with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WiredValue {
    /// A number.
    Number(f64),
    /// A transform, as a Transform pin carries it: 16 numbers row by row, multiplying a column.
    Transform([f64; 16]),
}

impl From<f64> for WiredValue {
    fn from(number: f64) -> Self {
        Self::Number(number)
    }
}

/// `numbers`, a matrix multiplying a column row by row, as USD's matrix multiplying a row: the
/// same numbers, transposed. Its own inverse.
pub(crate) fn transposed(numbers: [f64; 16]) -> [f64; 16] {
    std::array::from_fn(|index| numbers[(index % 4) * 4 + index / 4])
}

impl SceneStage {
    /// Open the scene file at `source` under the override layer `overrides_usda`, writing what
    /// the stage reads from into `scratch_folder`. An empty override layer is one with no edits.
    pub fn open(
        source: &Path,
        overrides_usda: &str,
        scratch_folder: &Path,
    ) -> Result<Self, SceneRefusal> {
        // An empty path names no file: a scene that starts at a node adding an object.
        let kind = (!source.as_os_str().is_empty())
            .then(|| SceneFileKind::of_the_file(source))
            .transpose()?;
        if kind.is_some() && !source.is_file() {
            return Err(SceneRefusal::Missing {
                path: source.to_path_buf(),
            });
        }
        std::fs::create_dir_all(scratch_folder)
            .map_err(|failure| SceneRefusal::scratch_folder(scratch_folder, failure))?;
        // The stage names a sublayer by its path with every link resolved, so the override
        // layer is looked up under that path too: a macOS temporary folder is under `/var`, a
        // link to `/private/var`.
        let scratch_folder = &std::fs::canonicalize(scratch_folder)
            .map_err(|failure| SceneRefusal::scratch_folder(scratch_folder, failure))?;
        let root_layer = match kind {
            None => written_into(scratch_folder, EMPTY_SCENE_FILE_NAME, AN_EMPTY_SCENE)?,
            Some(SceneFileKind::Usd) => source.to_path_buf(),
            Some(SceneFileKind::Gltf) => {
                let usda = usda_of_the_gltf_scene(source, scratch_folder)?;
                written_into(scratch_folder, GLTF_SCENE_LAYER_FILE_NAME, &usda)?
            }
        };
        let override_layer = written_into(
            scratch_folder,
            OVERRIDE_LAYER_FILE_NAME,
            if overrides_usda.trim().is_empty() {
                AN_EMPTY_OVERRIDE_LAYER
            } else {
                overrides_usda
            },
        )?;
        let override_layer_path = layer_path(&override_layer)?;
        refuse_an_unreadable_override_layer(override_layer_path)?;
        written_into(scratch_folder, ADDED_LAYER_FILE_NAME, AN_EMPTY_ADDED_LAYER)?;
        let wired_layer = written_into(
            scratch_folder,
            WIRED_LAYER_FILE_NAME,
            &a_wired_layer_over_the_override_layer(),
        )?;
        let stage = usd::Stage::builder()
            .session_layer(layer_path(&wired_layer)?)
            .open(layer_path(&root_layer)?)
            .map_err(|failure| SceneRefusal::unreadable(source, failure))?;
        let override_layer_file = override_layer.clone();
        let override_layer = stage
            .layer(override_layer_path)
            .map_err(SceneRefusal::stage)?
            .ok_or(SceneRefusal::NoOverrideLayer)?
            .identifier()
            .to_string();
        Ok(Self {
            stage,
            override_layer,
            override_layer_file,
            added_gltf_layers: RefCell::default(),
            added_prims: RefCell::default(),
            decoded_textures: RefCell::default(),
            geometry_generation: Cell::new(a_new_geometry_generation()),
            bound_geometry: RefCell::default(),
        })
    }

    /// Replace the override layer with `overrides_usda`, as when the node's `overrides` input
    /// changes, without reading the scene file again. A broken layer is refused and the stage
    /// keeps the one it had.
    pub fn replace_overrides(&self, overrides_usda: &str) -> Result<(), SceneRefusal> {
        let folder = self.override_layer_file.parent().unwrap_or(Path::new("."));
        let candidate = written_into(
            folder,
            REPLACING_OVERRIDE_LAYER_FILE_NAME,
            if overrides_usda.trim().is_empty() {
                AN_EMPTY_OVERRIDE_LAYER
            } else {
                overrides_usda
            },
        )?;
        refuse_an_unreadable_override_layer(layer_path(&candidate)?)?;
        std::fs::rename(&candidate, &self.override_layer_file)
            .map_err(|failure| SceneRefusal::scratch_folder(folder, failure))?;
        self.override_layer_handle()?
            .reload(true)
            .map_err(SceneRefusal::stage)?;
        self.geometry_generation.set(a_new_geometry_generation());
        Ok(())
    }

    /// Replace the objects nodes down the scene wire added with `objects`, each a prim under
    /// `/Added` referencing its file, without reading the scene file again.
    pub fn replace_added(&self, objects: &[AddedObject]) -> Result<(), SceneRefusal> {
        let folder = self.override_layer_file.parent().unwrap_or(Path::new("."));
        let added =
            usda_of_the_added_objects(objects, folder, &mut self.added_gltf_layers.borrow_mut())?;
        let added_layer = written_into(folder, ADDED_LAYER_FILE_NAME, &added.usda)?;
        self.stage
            .layer(layer_path(&added_layer)?)
            .map_err(SceneRefusal::stage)?
            .ok_or(SceneRefusal::NoAddedLayer)?
            .reload(true)
            .map_err(SceneRefusal::stage)?;
        // An object moved or hidden keeps its meshes; one added, let go of or given another
        // file changes them.
        if *self.added_prims.borrow() != added.prims {
            self.geometry_generation.set(a_new_geometry_generation());
            self.added_prims.replace(added.prims.clone());
        }
        for (path, shape) in &added.prims {
            let prim = self.defined_prim(path)?;
            let typed = prim.type_name().map_err(SceneRefusal::stage)?.is_some();
            if !typed && prim.children().map_err(SceneRefusal::stage)?.is_empty() {
                return Err(SceneRefusal::unreadable(
                    shape,
                    "it names no default prim, so nothing of it can be added".to_owned(),
                ));
            }
        }
        Ok(())
    }

    /// What a renderer draws of the stage: its meshes, materials, textures, lights and first
    /// camera. Each texture is decoded the first time a drawing reads it, and kept.
    pub fn drawing(&self) -> Result<SceneDrawing, SceneRefusal> {
        drawing_of_the_stage(
            &self.stage,
            &mut self.decoded_textures.borrow_mut(),
            &mut self.bound_geometry.borrow_mut(),
            self.geometry_generation.get(),
        )
    }

    /// The transform the prim at `prim_path` composes to through its parents.
    pub fn world_transform_of(&self, prim_path: &str) -> Result<gf::Mat4d, SceneRefusal> {
        let prim = self.defined_prim(prim_path)?;
        world_transform(&self.stage, prim.path())
    }

    /// [`Self::world_transform_of`] at `time_code`, each transform operation's value there
    /// resolved from its time samples.
    pub fn world_transform_of_at(
        &self,
        prim_path: &str,
        time_code: f64,
    ) -> Result<gf::Mat4d, SceneRefusal> {
        let prim = self.defined_prim(prim_path)?;
        world_transform_at(
            &self.stage,
            prim.path(),
            Some(usd::TimeCode::new(time_code)),
        )
    }

    /// The first and last time code the transform of the prim at `prim_path` holds a time
    /// sample at, through its own transform operations and its parents', or `None` where its
    /// transform is not time-sampled.
    pub fn transform_time_span_of(
        &self,
        prim_path: &str,
    ) -> Result<Option<(f64, f64)>, SceneRefusal> {
        let prim = self.defined_prim(prim_path)?;
        transform_time_span(&self.stage, prim.path())
    }

    /// Every prim the stage defines, parents before their children; a prim that only an `over`
    /// names, such as an edit of another scene's prim, is left out.
    pub fn prims(&self) -> Result<Vec<ScenePrim>, SceneRefusal> {
        let mut prims = Vec::new();
        for prim in self.composed_prims()? {
            if !prim.is_defined().map_err(SceneRefusal::stage)? {
                continue;
            }
            let type_name = prim.type_name().map_err(SceneRefusal::stage)?;
            prims.push(ScenePrim {
                path: prim.path().to_string(),
                type_name: type_name
                    .map(|token| token.as_str().to_owned())
                    .unwrap_or_default(),
            });
        }
        Ok(prims)
    }

    /// The paths of the topmost prims the override layer edits that the stage does not define,
    /// in the stage's order.
    pub fn overridden_prims_the_scene_lacks(&self) -> Result<Vec<String>, SceneRefusal> {
        let override_layer = self
            .override_layer_handle()?
            .try_borrow()
            .map_err(SceneRefusal::stage)?;
        let defined = |prim: &usd::Prim| prim.is_defined().map_err(SceneRefusal::stage);
        let mut lacked = Vec::new();
        for prim in self.composed_prims()? {
            if !matches!(override_layer.prim(prim.path().clone()), Ok(Some(_))) || defined(&prim)? {
                continue;
            }
            let under_a_defined_prim =
                match prim.parent().filter(|parent| !parent.path().is_abs_root()) {
                    Some(parent) => defined(&parent)?,
                    None => true,
                };
            if under_a_defined_prim {
                lacked.push(prim.path().to_string());
            }
        }
        Ok(lacked)
    }

    /// Every prim the stage composes, defined or only overridden, parents before their
    /// children.
    fn composed_prims(&self) -> Result<Vec<usd::Prim>, SceneRefusal> {
        let mut paths = Vec::new();
        self.stage
            .traverse(usd::PrimPredicate::ALL, |path| paths.push(path.clone()))
            .map_err(SceneRefusal::stage)?;
        paths
            .into_iter()
            .map(|path| self.stage.prim(path).map_err(SceneRefusal::stage))
            .collect()
    }

    /// The prim at `prim_path`'s own transform as its pose, as it composes from every layer,
    /// or `None` for a prim with no transform of its own.
    pub fn pose_of(&self, prim_path: &str) -> Result<Option<PrimPose>, SceneRefusal> {
        let Some((prim, ops)) = self.transformable_prim(prim_path)? else {
            return Ok(None);
        };
        prim_pose::pose_of(&prim, &ops).map(Some)
    }

    /// The part of the prim at `prim_path`'s pose, `translate`, `rotate` or `scale`, that its
    /// `attribute` sets: one of USD's common transform operations its `xformOpOrder` lists.
    /// `None` for any other attribute, or a prim with no transform of its own.
    pub fn pose_part_set_by(
        &self,
        prim_path: &str,
        attribute: &str,
    ) -> Result<Option<&'static str>, SceneRefusal> {
        let Some((_, ops)) = self.transformable_prim(prim_path)? else {
            return Ok(None);
        };
        let listed = ops.order.iter().any(|op| op.as_str() == attribute);
        Ok(listed.then(|| prim_pose::part_name(attribute)).flatten())
    }

    /// Where the prim at `prim_path` has its own origin and axes in the stage, as an editor draws
    /// a gizmo on it, or `None` for a prim with no transform of its own or one the stage does not
    /// define, as a selection left over from another scene names.
    pub fn pivot_and_axes_of(&self, prim_path: &str) -> Result<Option<PivotAndAxes>, SceneRefusal> {
        let prim = match self.transformable_prim(prim_path) {
            Ok(Some((prim, _))) => prim,
            Ok(None) | Err(SceneRefusal::NoSuchPrim { .. }) => return Ok(None),
            Err(refusal) => return Err(refusal),
        };
        world_transform(&self.stage, prim.path())
            .map(PivotAndAxes::of)
            .map(Some)
    }

    /// Author the parts of the prim at `prim_path`'s pose that `edit` names in the override
    /// layer. A prim whose operations are USD's common `translate, rotateXYZ, scale` keeps them,
    /// each listed in its place; any other has its whole pose written as those three, which its
    /// `xformOpOrder` then lists in place of what it had, so it still sits where it did before
    /// the parts the edit names change. A `!resetXformStack!` it begins with is kept.
    pub fn set_pose(&self, prim_path: &str, edit: PoseEdit) -> Result<(), SceneRefusal> {
        let (prim, ops) =
            self.transformable_prim(prim_path)?
                .ok_or_else(|| SceneRefusal::NotTransformable {
                    path: prim_path.to_owned(),
                })?;
        let mut edited = PrimPose {
            translate: edit.translate.unwrap_or_default(),
            rotate: edit.rotate.unwrap_or_default(),
            scale: edit.scale.unwrap_or_default(),
        };
        let named = |operation: &str| match operation {
            prim_pose::TRANSLATE_OP => edit.translate.is_some(),
            prim_pose::ROTATE_XYZ_OP => edit.rotate.is_some(),
            _ => edit.scale.is_some(),
        };
        // Which operations are written: those the edit names on a prim that keeps its common
        // operations, and all three, the parts it leaves out as they compose now, on any other.
        let written: Vec<&str> = match &ops.common {
            Some(_) => COMMON_OPS.into_iter().filter(|op| named(op)).collect(),
            None => {
                let mut now = prim_pose::pose_of(&prim, &ops)?;
                for operation in COMMON_OPS.into_iter().filter(|op| !named(op)) {
                    if let (Some(part), Some(composed)) =
                        (edited.part_mut(operation), now.part_mut(operation))
                    {
                        *part = *composed;
                    }
                }
                COMMON_OPS.to_vec()
            }
        };
        let already_listed = |operation: &str| {
            ops.common
                .as_ref()
                .is_some_and(|listed| listed.contains(&operation))
        };
        let listed: Vec<&str> = COMMON_OPS
            .into_iter()
            .filter(|operation| written.contains(operation) || already_listed(operation))
            .collect();
        let rewrites_the_order = ops.common.as_ref() != Some(&listed);
        // Everything is checked before anything is written, so a refused edit writes nothing.
        for &operation in &written {
            if let Some(type_name) = type_holding_no_triple(&prim, operation)? {
                return Err(SceneRefusal::OperationHoldsNoTriple {
                    path: prim_path.to_owned(),
                    operation: operation.to_owned(),
                    type_name,
                });
            }
        }
        // A prim not in common form has every operation it lists replaced by the common three.
        let replaced = ops
            .common
            .is_none()
            .then(|| ops.operations())
            .into_iter()
            .flatten();
        let reordered = rewrites_the_order.then_some(XFORM_OP_ORDER);
        self.refuse_a_wired_operation(&prim, replaced.chain(reordered))?;
        self.edit_overrides()?;
        for operation in &written {
            if let Some(value) = edited.part_mut(operation) {
                author_triple(&prim, operation, *value)?;
            }
        }
        if rewrites_the_order {
            let operations: Vec<tf::Token> = ops
                .resets
                .then_some(RESET_XFORM_STACK)
                .into_iter()
                .chain(listed)
                .map(tf::Token::from)
                .collect();
            prim.attribute_builder(XFORM_OP_ORDER, "token[]")
                .variability(sdf::Variability::Uniform)
                .build()
                .map_err(SceneRefusal::authoring)?
                .set(operations)
                .map_err(SceneRefusal::authoring)?;
        }
        Ok(())
    }

    /// The Preview Surface inputs a person edits of the material the prim at `prim_path` is
    /// bound to, each as it composes, or `None` for a prim bound to no Preview Surface.
    pub fn material_inputs_of(
        &self,
        prim_path: &str,
    ) -> Result<Option<Vec<(&'static str, MaterialInputValue)>>, SceneRefusal> {
        let prim = self.defined_prim(prim_path)?;
        let Some(surface) = bound_preview_surface(&self.stage, prim.path())? else {
            return Ok(None);
        };
        Ok(Some(
            EDITABLE_INPUTS
                .into_iter()
                .map(|input| {
                    let value = match (texture_feeding(&self.stage, &surface, input)?, input) {
                        (Some(texture), _) => MaterialInputValue::Texture(texture),
                        (None, EditableInput::Color(color)) => MaterialInputValue::Value(
                            MaterialValue::Color(color.value_on(&surface).map(f64::from)),
                        ),
                        (None, EditableInput::Number(number)) => MaterialInputValue::Value(
                            MaterialValue::Number(number.value_on(&surface).into()),
                        ),
                    };
                    Ok((input.name(), value))
                })
                .collect::<Result<_, SceneRefusal>>()?,
        ))
    }

    /// The blend shape weights the prim at `prim_path` holds, as a wire drives them, by name:
    /// a glTF node's targets', an animation's, or one a wire drives on it.
    pub fn blend_shape_weights_of(
        &self,
        prim_path: &str,
    ) -> Result<Vec<(String, f64)>, SceneRefusal> {
        blend_shape_weights_of(&self.defined_prim(prim_path)?)
    }

    /// The transform each joint of the skeleton at `prim_path` is posed by relative to its
    /// parent, by the `joint:` attribute a wire poses it through, as that wire's transform
    /// drives it: 16 numbers row by row, multiplying a column. Empty for a prim that is no
    /// skeleton.
    pub fn joint_poses_of(
        &self,
        prim_path: &str,
    ) -> Result<Vec<(String, [f64; 16])>, SceneRefusal> {
        Ok(joint_poses_of(&self.defined_prim(prim_path)?)?
            .into_iter()
            .map(|(attribute, pose)| (attribute, transposed(pose.0)))
            .collect())
    }

    /// The path of the Preview Surface shader the prim at `prim_path` is bound to, whose
    /// `inputs:` attributes its material inputs are, or `None` for a prim bound to none.
    pub fn bound_surface_of(&self, prim_path: &str) -> Result<Option<String>, SceneRefusal> {
        let prim = self.defined_prim(prim_path)?;
        Ok(bound_preview_surface(&self.stage, prim.path())?
            .map(|surface| surface.path().to_string()))
    }

    /// Author the material input `input_name` of the Preview Surface the prim at `prim_path`
    /// is bound to as `value`, in the override layer. Every prim bound to that material shows
    /// it. Refuses an input that is not edited, a value of the wrong shape, a prim bound to no
    /// Preview Surface, and an input a texture feeds.
    pub fn set_material_input(
        &self,
        prim_path: &str,
        input_name: &str,
        value: MaterialValue,
    ) -> Result<(), SceneRefusal> {
        let misshapen = |expected| SceneRefusal::MisshapenMaterialValue {
            input: input_name.to_owned(),
            expected,
        };
        let input = EDITABLE_INPUTS
            .into_iter()
            .find(|input| input.name() == input_name)
            .ok_or_else(|| SceneRefusal::NotAnEditableInput {
                input: input_name.to_owned(),
                accepted: EDITABLE_INPUTS
                    .map(|input| format!("{} ({})", input.name(), input.shape()))
                    .join(", "),
            })?;
        let (type_name, value) = match (input, value) {
            (EditableInput::Color(..), MaterialValue::Color(color)) => (
                "color3f",
                vt::Value::from(gf::Vec3f::from(color.map(|component| component as f32))),
            ),
            (EditableInput::Number(..), MaterialValue::Number(number)) => {
                ("float", vt::Value::from(number as f32))
            }
            (input, _) => return Err(misshapen(input.shape())),
        };
        let prim = self.defined_prim(prim_path)?;
        let surface = bound_preview_surface(&self.stage, prim.path())?.ok_or_else(|| {
            SceneRefusal::NoBoundSurface {
                path: prim_path.to_owned(),
                input: input_name.to_owned(),
            }
        })?;
        if let Some(texture) = texture_feeding(&self.stage, &surface, input)? {
            return Err(SceneRefusal::InputFedByATexture {
                path: prim_path.to_owned(),
                input: input_name.to_owned(),
                texture,
            });
        }
        self.edit_overrides()?;
        surface
            .create_attribute(input.attribute(), type_name)
            .map_err(SceneRefusal::authoring)?
            .set(value)
            .map_err(SceneRefusal::authoring)?;
        Ok(())
    }

    /// The override layer as USDA text: every edit made to the stage, and nothing of the file.
    pub fn overrides_usda(&self) -> Result<String, SceneRefusal> {
        self.override_layer_handle()?
            .export_to_string()
            .map_err(SceneRefusal::stage)
    }

    /// Drive the prim at `prim_path`'s `attribute` to `value` in the wired layer, stronger than
    /// the override layer and never saved in it.
    ///
    /// A number drives a scalar attribute, each component of a three-component one or of an
    /// array of them, and one the prim lacks, which is made a `double`, or a `double3` for its
    /// translate so a later move still composes. A transform drives a `matrix4d`, made one where
    /// the prim lacks it. Refuses an attribute of any other type.
    pub fn drive(
        &self,
        prim_path: &str,
        attribute: &str,
        value: impl Into<WiredValue>,
    ) -> Result<(), SceneRefusal> {
        let prim = self.defined_prim(prim_path)?;
        if !leaves_the_geometry_as_it_is(attribute) {
            self.geometry_generation.set(a_new_geometry_generation());
        }
        let declared = prim
            .attribute(attribute)
            .type_name()
            .map_err(SceneRefusal::stage)?
            .map(|type_name| type_name.as_str().to_owned());
        match value.into() {
            WiredValue::Number(number) => {
                self.drive_number(&prim, prim_path, attribute, declared.as_deref(), number)
            }
            WiredValue::Transform(numbers) => {
                self.drive_transform(&prim, prim_path, attribute, declared, numbers)
            }
        }
    }

    /// Drive `prim`'s `attribute`, declared `declared` or not at all, to the transform `numbers`
    /// writes row by row, multiplying a column, as USD's `matrix4d` takes its transpose.
    fn drive_transform(
        &self,
        prim: &usd::Prim,
        prim_path: &str,
        attribute: &str,
        declared: Option<String>,
        numbers: [f64; 16],
    ) -> Result<(), SceneRefusal> {
        if let Some(type_name) = declared.filter(|type_name| type_name != MATRIX) {
            return Err(SceneRefusal::NotDrivenByATransform {
                path: prim_path.to_owned(),
                attribute: attribute.to_owned(),
                type_name,
            });
        }
        self.edit_into(self.stage.edit_target_session(), SceneRefusal::NoWiredLayer)?;
        prim.create_attribute(attribute, MATRIX)
            .map_err(SceneRefusal::authoring)?
            .set(gf::Mat4d(transposed(numbers)))
            .map_err(SceneRefusal::authoring)?;
        Ok(())
    }

    /// Drive `prim`'s `attribute`, declared `declared` or not at all, to the number `value`.
    fn drive_number(
        &self,
        prim: &usd::Prim,
        prim_path: &str,
        attribute: &str,
        declared: Option<&str>,
        value: f64,
    ) -> Result<(), SceneRefusal> {
        let (wired_type, type_name) = match declared {
            None if attribute == TRANSLATE_OP => (WiredType::Double3, "double3"),
            None => (WiredType::Double, "double"),
            Some(type_name) => (
                WiredType::of(type_name).ok_or_else(|| SceneRefusal::NotDrivenByANumber {
                    path: prim_path.to_owned(),
                    attribute: attribute.to_owned(),
                    type_name: type_name.to_owned(),
                })?,
                type_name,
            ),
        };
        // An array keeps its length, each element taking the number, as a per-vertex primvar
        // must; an empty or unauthored one takes one element.
        let array_length = match wired_type {
            WiredType::Float3Array => value_of::<Vec<gf::Vec3f>>(&prim.attribute(attribute))?
                .map_or(1, |elements| elements.len().max(1)),
            WiredType::Double3Array => value_of::<Vec<gf::Vec3d>>(&prim.attribute(attribute))?
                .map_or(1, |elements| elements.len().max(1)),
            _ => 0,
        };
        self.edit_into(self.stage.edit_target_session(), SceneRefusal::NoWiredLayer)?;
        let attribute = prim
            .create_attribute(attribute, type_name)
            .map_err(SceneRefusal::authoring)?;
        let as_float = value as f32;
        match wired_type {
            WiredType::Bool => attribute.set(value >= 0.5),
            WiredType::Float => attribute.set(as_float),
            WiredType::Double => attribute.set(value),
            WiredType::Int => attribute.set(value.round() as i32),
            WiredType::Float3 => attribute.set(gf::Vec3f::from([as_float; 3])),
            WiredType::Double3 => attribute.set(gf::Vec3d::from([value; 3])),
            WiredType::Float3Array => {
                attribute.set(vec![gf::Vec3f::from([as_float; 3]); array_length])
            }
            WiredType::Double3Array => {
                attribute.set(vec![gf::Vec3d::from([value; 3]); array_length])
            }
        }
        .map_err(SceneRefusal::authoring)?;
        Ok(())
    }

    /// Stop driving the prim at `prim_path`'s `attribute`, so it composes from the override
    /// layer and the file again. A prim the stage no longer holds, or a path no prim could have,
    /// was never driven, so letting it go does nothing.
    pub fn stop_driving(&self, prim_path: &str, attribute: &str) -> Result<(), SceneRefusal> {
        let Ok(path) = sdf::Path::new(prim_path).and_then(|prim| prim.append_property(attribute))
        else {
            return Ok(());
        };
        if !leaves_the_geometry_as_it_is(attribute) {
            self.geometry_generation.set(a_new_geometry_generation());
        }
        self.edit_into(self.stage.edit_target_session(), SceneRefusal::NoWiredLayer)?;
        self.stage
            .remove_property(path)
            .map_err(SceneRefusal::authoring)?;
        Ok(())
    }

    /// The composed value of the prim at `prim_path`'s `attribute`, as a wire drives it, if it
    /// has one of a type a wire drives.
    pub fn driven_value_of(
        &self,
        prim_path: &str,
        attribute: &str,
    ) -> Result<Option<DrivenValue>, SceneRefusal> {
        let attribute = self.defined_prim(prim_path)?.attribute(attribute);
        let Some(type_name) = attribute.type_name().map_err(SceneRefusal::stage)? else {
            return Ok(None);
        };
        if type_name.as_str() == MATRIX {
            return Ok(value_of::<gf::Mat4d>(&attribute)?
                .map(|matrix| DrivenValue::Transform(transposed(matrix.0))));
        }
        let Some(wired_type) = WiredType::of(type_name.as_str()) else {
            return Ok(None);
        };
        let triple =
            |vector: gf::Vec3f| DrivenValue::Triple([vector.x, vector.y, vector.z].map(f64::from));
        Ok(match wired_type {
            WiredType::Bool => {
                value_of::<bool>(&attribute)?.map(|on| DrivenValue::Number(f64::from(u8::from(on))))
            }
            WiredType::Float => {
                value_of::<f32>(&attribute)?.map(|value| DrivenValue::Number(value.into()))
            }
            WiredType::Double => value_of::<f64>(&attribute)?.map(DrivenValue::Number),
            WiredType::Int => {
                value_of::<i32>(&attribute)?.map(|value| DrivenValue::Number(value.into()))
            }
            WiredType::Float3 => value_of::<gf::Vec3f>(&attribute)?.map(triple),
            WiredType::Double3 => value_of::<gf::Vec3d>(&attribute)?
                .map(|vector| DrivenValue::Triple([vector.x, vector.y, vector.z])),
            WiredType::Float3Array => value_of::<Vec<gf::Vec3f>>(&attribute)?
                .and_then(|vectors| vectors.first().copied())
                .map(triple),
            WiredType::Double3Array => value_of::<Vec<gf::Vec3d>>(&attribute)?
                .and_then(|vectors| vectors.first().copied())
                .map(|vector| DrivenValue::Triple([vector.x, vector.y, vector.z])),
        })
    }

    /// Refuse an edit of `prim` that would replace one of `attributes`, its operations or its
    /// `xformOpOrder`, where the wired layer drives it: the wire would stop moving the prim, and
    /// the value it drives would be saved in the override layer.
    fn refuse_a_wired_operation<'a>(
        &self,
        prim: &usd::Prim,
        attributes: impl Iterator<Item = &'a str>,
    ) -> Result<(), SceneRefusal> {
        let wired_layer = self
            .stage
            .session_layer()
            .ok_or(SceneRefusal::NoWiredLayer)?
            .try_borrow()
            .map_err(SceneRefusal::stage)?;
        for attribute in attributes {
            let driven = prim
                .path()
                .append_property(attribute)
                .ok()
                .and_then(|path| wired_layer.attribute(path).ok().flatten())
                .is_some();
            if driven {
                return Err(SceneRefusal::PoseDrivenByAWire {
                    path: prim.path().as_str().to_owned(),
                    attribute: attribute.to_owned(),
                });
            }
        }
        Ok(())
    }

    /// The override layer, as the stage holds it.
    fn override_layer_handle(&self) -> Result<sdf::LayerHandle, SceneRefusal> {
        self.stage
            .layer(&self.override_layer)
            .map_err(SceneRefusal::stage)?
            .ok_or(SceneRefusal::NoOverrideLayer)
    }

    /// Point the stage's edits at the override layer.
    fn edit_overrides(&self) -> Result<(), SceneRefusal> {
        self.edit_into(
            self.stage.edit_target_for_local_layer(&self.override_layer),
            SceneRefusal::NoOverrideLayer,
        )
    }

    /// Point the stage's edits at `target`, refusing with `missing` when the stage lacks it.
    fn edit_into(
        &self,
        target: Option<usd::EditTarget>,
        missing: SceneRefusal,
    ) -> Result<(), SceneRefusal> {
        self.stage
            .set_edit_target(target.ok_or(missing)?)
            .map_err(SceneRefusal::authoring)
    }

    /// The prim at `prim_path` with its operations, or `None` for a prim with no transform of
    /// its own.
    fn transformable_prim(
        &self,
        prim_path: &str,
    ) -> Result<Option<(usd::Prim, OpOrder)>, SceneRefusal> {
        let prim = self.defined_prim(prim_path)?;
        let ops = OpOrder::of(&prim)?;
        Ok(prim_pose::is_transformable(&prim, &ops)?.then_some((prim, ops)))
    }

    fn defined_prim(&self, prim_path: &str) -> Result<usd::Prim, SceneRefusal> {
        let no_such_prim = || SceneRefusal::NoSuchPrim {
            path: prim_path.to_owned(),
        };
        let path = sdf::Path::new(prim_path).map_err(|_| no_such_prim())?;
        let prim = self.stage.prim(path).map_err(SceneRefusal::stage)?;
        prim.is_defined()
            .map_err(SceneRefusal::stage)?
            .then_some(prim)
            .ok_or_else(no_such_prim)
    }
}

/// The type of `prim`'s `operation`, as it composes, where it is one a triple cannot be
/// authored as, or `None` for an operation unauthored or of type `float3` or `double3`.
fn type_holding_no_triple(
    prim: &usd::Prim,
    operation: &str,
) -> Result<Option<String>, SceneRefusal> {
    Ok(prim
        .attribute(operation)
        .type_name()
        .map_err(SceneRefusal::stage)?
        .map(|type_name| type_name.as_str().to_owned())
        .filter(|type_name| !matches!(type_name.as_str(), "float3" | "double3")))
}

/// Author the transform operation `operation` of `prim` as `value` where the stage's edits go:
/// as a `float3` where the prim declares it one, which an opinion over it must match, and
/// otherwise as a `double3`.
fn author_triple(prim: &usd::Prim, operation: &str, value: [f64; 3]) -> Result<(), SceneRefusal> {
    let declared_as_float = prim
        .attribute(operation)
        .type_name()
        .map_err(SceneRefusal::stage)?
        .is_some_and(|type_name| type_name.as_str() == "float3");
    let (type_name, value) = if declared_as_float {
        (
            "float3",
            vt::Value::from(gf::Vec3f::from(value.map(|component| component as f32))),
        )
    } else {
        ("double3", vt::Value::from(gf::Vec3d::from(value)))
    };
    prim.create_attribute(operation, type_name)
        .map_err(SceneRefusal::authoring)?
        .set(value)
        .map_err(SceneRefusal::authoring)?;
    Ok(())
}

/// The type a transform drives.
const MATRIX: &str = "matrix4d";

/// The attribute types a wired number drives, by how the number is written into each.
#[derive(Debug, Clone, Copy)]
enum WiredType {
    /// On for a number of a half or more.
    Bool,
    Float,
    Double,
    Int,
    Float3,
    Double3,
    Float3Array,
    Double3Array,
}

impl WiredType {
    fn of(type_name: &str) -> Option<Self> {
        Some(match type_name {
            "bool" => Self::Bool,
            "float" => Self::Float,
            "double" => Self::Double,
            "int" => Self::Int,
            "float3" | "color3f" | "vector3f" | "point3f" | "normal3f" => Self::Float3,
            "double3" | "color3d" | "vector3d" | "point3d" | "normal3d" => Self::Double3,
            "float3[]" | "color3f[]" | "vector3f[]" | "point3f[]" | "normal3f[]" => {
                Self::Float3Array
            }
            "double3[]" | "color3d[]" | "vector3d[]" | "point3d[]" | "normal3d[]" => {
                Self::Double3Array
            }
            _ => return None,
        })
    }
}

/// The composed value of `attribute` as a `T`, if it has one.
fn value_of<T>(attribute: &usd::Attribute) -> Result<Option<T>, SceneRefusal>
where
    T: openusd::vt::FromValue,
    T::Error: Into<openusd::Error>,
{
    attribute.get::<T>().map_err(SceneRefusal::stage)
}
