// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One Scene node's USD stage: the scene file as the root layer, under an override layer that
//! holds every edit, so the file itself is never written. The override layer is the stage's
//! session layer, the strongest layer a stage has, which USD keeps apart from the root layer
//! so that edits never reach the file a stage was opened from.

use std::path::{Path, PathBuf};

use openusd::{gf, sdf, tf, usd};

use crate::gltf_scene_layer::usda_of_the_gltf_scene;
use crate::scene_refusal::SceneRefusal;

/// The override layer's file in the stage's scratch folder, written from the
/// text the node holds before the stage opens it.
const OVERRIDE_LAYER_FILE_NAME: &str = "overrides.usda";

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
        let stage = usd::Stage::builder()
            .session_layer(layer_path(&override_layer)?)
            .open(layer_path(&root_layer)?)
            .map_err(|failure| SceneRefusal::unreadable(source, failure))?;
        Ok(Self { stage })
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
            .edit_target_session()
            .ok_or(SceneRefusal::NoOverrideLayer)?;
        self.stage
            .set_edit_target(into_the_override_layer)
            .map_err(SceneRefusal::authoring)?;
        // A translate the scene declares as `float3` keeps its type, which an override of it
        // must match; any other is written as `double3`.
        let declared_as_float = matches!(
            prim.attribute(TRANSLATE_OP).get::<gf::Vec3f>(),
            Ok(Some(_))
        );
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
            .session_layer()
            .ok_or(SceneRefusal::NoOverrideLayer)?
            .export_to_string()
            .map_err(SceneRefusal::stage)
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
