// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Why a Scene node's stage could not open or take an edit, in words the node fails with.

use std::fmt::Display;
use std::path::{Path, PathBuf};

/// A scene file the stage could not open, or an edit it could not take.
#[derive(Debug, thiserror::Error)]
pub enum SceneRefusal {
    /// The file's extension names no scene format.
    #[error(
        "{} is not a scene file: a Scene node opens .usd, .usda, .usdc, .usdz, .gltf and .glb",
        path.display()
    )]
    NotASceneFile { path: PathBuf },
    /// No file is at the path.
    #[error("the scene file {} is missing", path.display())]
    Missing { path: PathBuf },
    /// The file is there but is not a scene the parser reads.
    #[error("the scene file {} could not be read: {reason}", path.display())]
    Unreadable { path: PathBuf, reason: String },
    /// A sound file does not decode.
    #[error("the sound file {} could not be read: {reason}", path.display())]
    SoundUnreadable { path: PathBuf, reason: String },
    /// The override layer's text is not USDA the parser reads.
    #[error("the scene's override layer could not be read: {reason}")]
    OverridesUnreadable { reason: String },
    /// A path the stage reads from is not UTF-8, which USD's layer paths must be.
    #[error("the path {} is not UTF-8, which a USD layer path must be", path.display())]
    PathNotUtf8 { path: PathBuf },
    /// The stage's scratch folder could not be written.
    #[error("the scene's scratch folder {} could not be written: {reason}", folder.display())]
    ScratchFolder { folder: PathBuf, reason: String },
    /// The stage has no prim at the path an edit names.
    #[error("the scene has no prim at {path}")]
    NoSuchPrim { path: String },
    /// A node down the scene wire names a part it cannot drive.
    #[error("the part {path} is not driven: {reason}")]
    PartNotDriven { path: String, reason: String },
    /// An edit sets the pose of a prim with no transform of its own.
    #[error("the prim {path} has no transform of its own, so it is not moved, turned or scaled")]
    NotTransformable { path: String },
    /// An edit of a prim's pose would replace an operation a wire drives, or the operation
    /// order: the wire would stop moving the prim, and the value it drives would be saved.
    #[error(
        "a wire drives {attribute} of {path}, which this edit of its pose would replace: \
         disconnect the wire first, or edit what the wire leaves alone"
    )]
    PoseDrivenByAWire { path: String, attribute: String },
    /// An edit of a prim's pose would write a translate, rotation or scale the prim declares as
    /// a type that holds no three numbers, which a wire driving it as a number also makes it.
    #[error(
        "{path}'s {operation} is a {type_name}, which cannot take the three numbers this edit of \
         its pose writes"
    )]
    OperationHoldsNoTriple {
        path: String,
        operation: String,
        type_name: String,
    },
    /// An edit sets a material input of a prim bound to no Preview Surface.
    #[error("the prim {path} draws through no MaterialX document, so it has no {input} to set")]
    NoMaterialXDocument { path: String, input: String },
    #[error("the prim {path} is bound to no Preview Surface material, so it has no {input} to set")]
    NoBoundSurface { path: String, input: String },
    /// An edit sets a material input a texture feeds, which a value set on it would not change.
    #[error(
        "the {input} of {path}'s material is fed by the texture {texture}, so a value set on it \
         would not show"
    )]
    InputFedByATexture {
        path: String,
        input: String,
        texture: String,
    },
    /// An edit names a material input that is not edited.
    #[error("{input} is not a material input a Scene sets: it sets {accepted}")]
    NotAnEditableInput { input: String, accepted: String },
    /// An edit gives a material input a value of the wrong shape.
    #[error("a material's {input} takes {expected}")]
    MisshapenMaterialValue {
        input: String,
        expected: &'static str,
    },
    /// A wire drives an attribute of a type no number is written into.
    #[error(
        "the attribute {attribute} of {path} is a {type_name}, and a wired number drives a float, \
         double, int, bool, or a three-component attribute such as a color3f"
    )]
    NotDrivenByANumber {
        path: String,
        attribute: String,
        type_name: String,
    },
    /// A wired transform drives an attribute of a type other than a `matrix4d`.
    #[error(
        "the attribute {attribute} of {path} is a {type_name}, and a wired transform drives a \
         matrix4d"
    )]
    NotDrivenByATransform {
        path: String,
        attribute: String,
        type_name: String,
    },
    /// The stage holds more triangles than a Scene Render draws.
    #[error("the scene has {triangles} triangles, more than the {most} the Scene Render draws")]
    TooLargeToDraw { triangles: usize, most: usize },
    /// The stage's meshes, materials and lights take more records than the records texture a
    /// Scene Render draws from holds.
    #[error(
        "the scene's meshes, materials and lights take {texels} texels, more than the {most} \
         the Scene Render draws from"
    )]
    TooManyRecordsToDraw { texels: usize, most: usize },
    /// The stage's meshes' blend shapes and skins take more texels than the deformations
    /// texture a Scene Render draws from holds.
    #[error(
        "the scene's blend shapes and skins take {texels} texels, more than the {most} the Scene \
         Render draws from. To fix: give its meshes fewer points or fewer blend shapes, or skin fewer meshes"
    )]
    TooManyDeformationsToDraw { texels: usize, most: usize },
    /// The stage was opened without the override layer every edit goes to.
    #[error("the scene's stage has no override layer")]
    NoOverrideLayer,
    /// The stage was opened without the layer the objects nodes add are held in.
    #[error("the scene's stage has no layer of added objects")]
    NoAddedLayer,
    /// The stage was opened without the wired layer a wire drives a prim in.
    #[error("the scene's stage has no wired layer")]
    NoWiredLayer,
    /// The stage refused a query.
    #[error("the scene's stage refused a query: {reason}")]
    Stage { reason: String },
    /// The stage refused an edit, of the override layer or the wired layer.
    #[error("the scene's stage refused an edit: {reason}")]
    Authoring { reason: String },
}

impl SceneRefusal {
    pub(crate) fn unreadable(path: &Path, failure: impl Display) -> Self {
        Self::Unreadable {
            path: path.to_path_buf(),
            reason: failure.to_string(),
        }
    }

    pub(crate) fn scratch_folder(folder: &Path, failure: std::io::Error) -> Self {
        Self::ScratchFolder {
            folder: folder.to_path_buf(),
            reason: failure.to_string(),
        }
    }

    pub(crate) fn stage(failure: impl Display) -> Self {
        Self::Stage {
            reason: failure.to_string(),
        }
    }

    pub(crate) fn authoring(failure: impl Display) -> Self {
        Self::Authoring {
            reason: failure.to_string(),
        }
    }
}
