// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One Scene node's USD stage: the scene file as the root layer, under an override layer that
//! holds every edit, so the file itself is never written, under the wired layer, which holds the
//! values the node's wires drive its prims' attributes with and is never saved. Both live in the
//! stage's session layer stack, the strongest layers a stage has, which USD keeps apart from the
//! root layer so that edits never reach the file a stage was opened from: the wired layer is the
//! session layer and the override layer its one sublayer.

use std::path::{Path, PathBuf};

use openusd::{gf, sdf, tf, usd};

use crate::gltf_scene_layer::usda_of_the_gltf_scene;
use crate::scene_refusal::SceneRefusal;

/// The override layer's file in the stage's scratch folder, written from the
/// text the node holds before the stage opens it.
const OVERRIDE_LAYER_FILE_NAME: &str = "overrides.usda";

/// The wired layer's file in the stage's scratch folder: the session layer, over the override
/// layer.
const WIRED_LAYER_FILE_NAME: &str = "wired.usda";

/// What the wired layer holds as it opens: the override layer beneath it, and no opinions.
const A_WIRED_LAYER_OVER_THE_OVERRIDE_LAYER: &str =
    "#usda 1.0\n(\n    subLayers = [\n        @./overrides.usda@\n    ]\n)\n";

/// A glTF or GLB file, read into this USD layer in the scratch folder.
const GLTF_SCENE_LAYER_FILE_NAME: &str = "gltf-scene.usda";

/// What an empty override layer holds: a USDA header and no opinions.
const AN_EMPTY_OVERRIDE_LAYER: &str = "#usda 1.0\n";

/// The translate operation an edit moves a prim with.
const TRANSLATE_OP: &str = "xformOp:translate";

/// The attribute that lists a prim's transform operations, in the order they apply.
const XFORM_OP_ORDER: &str = "xformOpOrder";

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
}

/// A value a wire drives a prim's attribute to, as the attribute composes it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DrivenValue {
    /// A scalar attribute: `float`, `double` or `int`.
    Number(f64),
    /// A three-component attribute, such as a `color3f`, or the first element of an array of
    /// them, such as `primvars:displayColor`.
    Triple([f64; 3]),
}

impl SceneStage {
    /// Open the scene file at `source` under the override layer `overrides_usda`, writing what
    /// the stage reads from into `scratch_folder`. An empty override layer is one with no edits.
    pub fn open(
        source: &Path,
        overrides_usda: &str,
        scratch_folder: &Path,
    ) -> Result<Self, SceneRefusal> {
        let kind = SceneFileKind::of_the_file(source)?;
        if !source.is_file() {
            return Err(SceneRefusal::Missing {
                path: source.to_path_buf(),
            });
        }
        std::fs::create_dir_all(scratch_folder)
            .map_err(|failure| SceneRefusal::scratch_folder(scratch_folder, failure))?;
        let root_layer = match kind {
            SceneFileKind::Usd => source.to_path_buf(),
            SceneFileKind::Gltf => {
                let usda = usda_of_the_gltf_scene(source)?;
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
        // Opened on its own first, so a broken override layer is refused as the override layer
        // and not blamed on the scene file. The reason names the layer by its file name: the
        // scratch folder differs on each opening, and a reason that changed each time would be
        // reported as new each time.
        let override_layer_path = layer_path(&override_layer)?;
        usd::Stage::open(override_layer_path).map_err(|failure| {
            SceneRefusal::OverridesUnreadable {
                reason: failure
                    .to_string()
                    .replace(override_layer_path, OVERRIDE_LAYER_FILE_NAME),
            }
        })?;
        let wired_layer = written_into(
            scratch_folder,
            WIRED_LAYER_FILE_NAME,
            A_WIRED_LAYER_OVER_THE_OVERRIDE_LAYER,
        )?;
        let stage = usd::Stage::builder()
            .session_layer(layer_path(&wired_layer)?)
            .open(layer_path(&root_layer)?)
            .map_err(|failure| SceneRefusal::unreadable(source, failure))?;
        let override_layer = stage
            .layer(override_layer_path)
            .map_err(SceneRefusal::stage)?
            .ok_or(SceneRefusal::NoOverrideLayer)?
            .identifier()
            .to_string();
        Ok(Self {
            stage,
            override_layer,
        })
    }

    /// Every prim of the stage, parents before their children.
    pub fn prims(&self) -> Result<Vec<ScenePrim>, SceneRefusal> {
        let mut paths = Vec::new();
        self.stage
            .traverse(usd::PrimPredicate::ALL, |path| paths.push(path.clone()))
            .map_err(SceneRefusal::stage)?;
        paths
            .into_iter()
            .map(|path| {
                let path_text = path.to_string();
                let type_name = self
                    .stage
                    .prim(path)
                    .map_err(SceneRefusal::stage)?
                    .type_name()
                    .map_err(SceneRefusal::stage)?
                    .map(|token| token.as_str().to_owned())
                    .unwrap_or_default();
                Ok(ScenePrim {
                    path: path_text,
                    type_name,
                })
            })
            .collect()
    }

    /// Author the prim at `prim_path`'s `xformOp:translate` as `translate` in the override
    /// layer, putting the operation first in its `xformOpOrder` when the order lacks it. On a
    /// prim with other transform operations, the translate applies after them.
    pub fn set_translate(&self, prim_path: &str, translate: [f64; 3]) -> Result<(), SceneRefusal> {
        let prim = self.defined_prim(prim_path)?;
        let into_the_override_layer = self
            .stage
            .edit_target_for_local_layer(&self.override_layer)
            .ok_or(SceneRefusal::NoOverrideLayer)?;
        self.stage
            .set_edit_target(into_the_override_layer)
            .map_err(SceneRefusal::authoring)?;
        // A translate the scene declares as `float3` keeps its type, which an override of it
        // must match; any other is written as `double3`.
        let declared_as_float =
            matches!(prim.attribute(TRANSLATE_OP).get::<gf::Vec3f>(), Ok(Some(_)));
        if declared_as_float {
            let as_float: [f32; 3] = translate.map(|component| component as f32);
            prim.create_attribute(TRANSLATE_OP, "float3")
                .map_err(SceneRefusal::authoring)?
                .set(gf::Vec3f::from(as_float))
                .map_err(SceneRefusal::authoring)?;
        } else {
            prim.create_attribute(TRANSLATE_OP, "double3")
                .map_err(SceneRefusal::authoring)?
                .set(gf::Vec3d::from(translate))
                .map_err(SceneRefusal::authoring)?;
        }
        let order = prim.attribute(XFORM_OP_ORDER);
        let mut operations: Vec<tf::Token> = order
            .get()
            .map_err(SceneRefusal::stage)?
            .unwrap_or_default();
        if !operations
            .iter()
            .any(|operation| operation.as_str() == TRANSLATE_OP)
        {
            operations.insert(0, tf::Token::from(TRANSLATE_OP));
            prim.attribute_builder(XFORM_OP_ORDER, "token[]")
                .variability(sdf::Variability::Uniform)
                .build()
                .map_err(SceneRefusal::authoring)?
                .set(operations)
                .map_err(SceneRefusal::authoring)?;
        }
        Ok(())
    }

    /// The composed value of the prim at `prim_path`'s `xformOp:translate`, double or float,
    /// if it has one.
    pub fn translate_of(&self, prim_path: &str) -> Result<Option<[f64; 3]>, SceneRefusal> {
        let translate = self.defined_prim(prim_path)?.attribute(TRANSLATE_OP);
        if let Ok(Some(double)) = translate.get::<gf::Vec3d>() {
            return Ok(Some([double.x, double.y, double.z]));
        }
        let float: Option<gf::Vec3f> = translate.get().map_err(SceneRefusal::stage)?;
        Ok(float.map(|float| [float.x.into(), float.y.into(), float.z.into()]))
    }

    /// The override layer as USDA text: every edit made to the stage, and nothing of the file.
    pub fn overrides_usda(&self) -> Result<String, SceneRefusal> {
        self.stage
            .layer(&self.override_layer)
            .map_err(SceneRefusal::stage)?
            .ok_or(SceneRefusal::NoOverrideLayer)?
            .export_to_string()
            .map_err(SceneRefusal::stage)
    }

    /// Drive the prim at `prim_path`'s `attribute` to `value` in the wired layer, stronger than
    /// the override layer and never saved in it: a scalar attribute takes the value, a
    /// three-component one or an array of them takes it in each component, and an attribute
    /// the prim lacks is made a `double`. Refuses an attribute of any other type.
    pub fn drive(&self, prim_path: &str, attribute: &str, value: f64) -> Result<(), SceneRefusal> {
        let prim = self.defined_prim(prim_path)?;
        let declared = prim
            .attribute(attribute)
            .type_name()
            .map_err(SceneRefusal::stage)?
            .map(|type_name| type_name.as_str().to_owned());
        let wired_type = match declared.as_deref() {
            None => WiredType::Double,
            Some(type_name) => {
                WiredType::of(type_name).ok_or_else(|| SceneRefusal::NotDrivenByANumber {
                    path: prim_path.to_owned(),
                    attribute: attribute.to_owned(),
                    type_name: type_name.to_owned(),
                })?
            }
        };
        let into_the_wired_layer = self
            .stage
            .edit_target_session()
            .ok_or(SceneRefusal::NoOverrideLayer)?;
        self.stage
            .set_edit_target(into_the_wired_layer)
            .map_err(SceneRefusal::authoring)?;
        let type_name = declared.as_deref().unwrap_or("double");
        let attribute = prim
            .create_attribute(attribute, type_name)
            .map_err(SceneRefusal::authoring)?;
        let as_float = value as f32;
        match wired_type {
            WiredType::Float => attribute.set(as_float),
            WiredType::Double => attribute.set(value),
            WiredType::Int => attribute.set(value.round() as i32),
            WiredType::Float3 => attribute.set(gf::Vec3f::from([as_float; 3])),
            WiredType::Double3 => attribute.set(gf::Vec3d::from([value; 3])),
            WiredType::Float3Array => attribute.set(vec![gf::Vec3f::from([as_float; 3])]),
        }
        .map_err(SceneRefusal::authoring)?;
        Ok(())
    }

    /// Stop driving the prim at `prim_path`'s `attribute`, so it composes from the override
    /// layer and the file again. A prim the stage no longer holds is let go of too.
    pub fn stop_driving(&self, prim_path: &str, attribute: &str) -> Result<(), SceneRefusal> {
        let Ok(path) = sdf::Path::new(prim_path).and_then(|prim| prim.append_property(attribute))
        else {
            return Ok(());
        };
        let into_the_wired_layer = self
            .stage
            .edit_target_session()
            .ok_or(SceneRefusal::NoOverrideLayer)?;
        self.stage
            .set_edit_target(into_the_wired_layer)
            .map_err(SceneRefusal::authoring)?;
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
        let Some(wired_type) = WiredType::of(type_name.as_str()) else {
            return Ok(None);
        };
        let triple = |vector: [f32; 3]| DrivenValue::Triple(vector.map(f64::from));
        Ok(match wired_type {
            WiredType::Float => attribute
                .get::<f32>()
                .map_err(SceneRefusal::stage)?
                .map(|value| DrivenValue::Number(value.into())),
            WiredType::Double => attribute
                .get::<f64>()
                .map_err(SceneRefusal::stage)?
                .map(DrivenValue::Number),
            WiredType::Int => attribute
                .get::<i32>()
                .map_err(SceneRefusal::stage)?
                .map(|value| DrivenValue::Number(value.into())),
            WiredType::Float3 => attribute
                .get::<gf::Vec3f>()
                .map_err(SceneRefusal::stage)?
                .map(|vector| triple([vector.x, vector.y, vector.z])),
            WiredType::Double3 => attribute
                .get::<gf::Vec3d>()
                .map_err(SceneRefusal::stage)?
                .map(|vector| DrivenValue::Triple([vector.x, vector.y, vector.z])),
            WiredType::Float3Array => attribute
                .get::<Vec<gf::Vec3f>>()
                .map_err(SceneRefusal::stage)?
                .and_then(|vectors| vectors.first().copied())
                .map(|vector| triple([vector.x, vector.y, vector.z])),
        })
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

/// The attribute types a wired number drives, by how the number is written into each.
#[derive(Debug, Clone, Copy)]
enum WiredType {
    Float,
    Double,
    Int,
    Float3,
    Double3,
    Float3Array,
}

impl WiredType {
    fn of(type_name: &str) -> Option<Self> {
        Some(match type_name {
            "float" => Self::Float,
            "double" => Self::Double,
            "int" => Self::Int,
            "float3" | "color3f" | "vector3f" | "point3f" | "normal3f" => Self::Float3,
            "double3" | "color3d" | "vector3d" | "point3d" | "normal3d" => Self::Double3,
            "float3[]" | "color3f[]" => Self::Float3Array,
            _ => return None,
        })
    }
}

fn written_into(folder: &Path, file_name: &str, text: &str) -> Result<PathBuf, SceneRefusal> {
    let path = folder.join(file_name);
    std::fs::write(&path, text).map_err(|failure| SceneRefusal::scratch_folder(folder, failure))?;
    Ok(path)
}

fn layer_path(path: &Path) -> Result<&str, SceneRefusal> {
    path.to_str().ok_or_else(|| SceneRefusal::PathNotUtf8 {
        path: path.to_path_buf(),
    })
}
