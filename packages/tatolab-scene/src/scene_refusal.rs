// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Why a Scene node's stage could not open or take an edit, in words the node fails with.

use std::path::Path;

/// A scene file the stage could not open, or an edit it could not take.
#[derive(Debug, thiserror::Error)]
pub enum SceneRefusal {
    /// The file's extension names no scene format.
    #[error(
        "{path} is not a scene file: a Scene node opens .usd, .usda, .usdc, .usdz, .gltf and .glb"
    )]
    NotASceneFile { path: String },
    /// No file is at the path.
    #[error("the scene file {path} is missing")]
    Missing { path: String },
    /// The file is there but is not a scene the parser reads.
    #[error("the scene file {path} could not be read: {reason}")]
    Unreadable { path: String, reason: String },
    /// The stage's scratch folder could not be written.
    #[error("the scene's scratch folder {folder} could not be written: {reason}")]
    ScratchFolder { folder: String, reason: String },
    /// The stage has no prim at the path an edit names.
    #[error("the scene has no prim at {path}")]
    NoSuchPrim { path: String },
    /// The stage refused a query.
    #[error("the scene's stage refused a query: {reason}")]
    Stage { reason: String },
    /// The override layer refused an edit.
    #[error("the scene's override layer refused an edit: {reason}")]
    Authoring { reason: String },
}

impl SceneRefusal {
    pub(crate) fn scratch_folder(folder: &Path, failure: std::io::Error) -> Self {
        Self::ScratchFolder {
            folder: folder.display().to_string(),
            reason: failure.to_string(),
        }
    }

    pub(crate) fn stage(failure: impl std::fmt::Display) -> Self {
        Self::Stage {
            reason: failure.to_string(),
        }
    }

    pub(crate) fn authoring(failure: impl std::fmt::Display) -> Self {
        Self::Authoring {
            reason: failure.to_string(),
        }
    }
}
