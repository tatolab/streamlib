// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The layers of a stage's scratch folder that are replaced while the stage is open, held in
//! memory. A wire may replace one with every frame, and a file cut short and written again that
//! often waits for the disk now and then, which holds the frame up.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::SystemTime;

use openusd::{ar, usd};

use super::layer_path;
use crate::scene_refusal::SceneRefusal;

/// What each layer replaced since the stage opened was last replaced with, by its file.
#[derive(Clone, Default)]
pub(crate) struct LayersInMemory {
    texts: Rc<RefCell<HashMap<PathBuf, Vec<u8>>>>,
    /// Those the stage has edited since, which hold something else than their text.
    edited: Rc<RefCell<HashSet<PathBuf>>>,
}

impl LayersInMemory {
    /// Replace what `file_name` in `folder`, a layer of `stage`'s session layer stack, holds with
    /// `usda`, and have the stage read it again. Text it already holds changes nothing.
    pub(crate) fn replace(
        &self,
        stage: &usd::Stage,
        folder: &Path,
        file_name: &str,
        usda: &str,
    ) -> Result<(), SceneRefusal> {
        let file = folder.join(file_name);
        let is_edited = self.edited.borrow_mut().remove(&file);
        let held = self
            .texts
            .borrow_mut()
            .insert(file.clone(), usda.as_bytes().to_vec());
        if !is_edited && held.as_deref() == Some(usda.as_bytes()) {
            return Ok(());
        }
        let read_again = read_again(stage, &file);
        if read_again.is_err() {
            // The layer keeps what it held, which the next text is compared with.
            if is_edited {
                self.edited.borrow_mut().insert(file.clone());
            }
            let mut layers = self.texts.borrow_mut();
            match held {
                Some(held) => layers.insert(file, held),
                None => layers.remove(&file),
            };
        }
        read_again
    }

    /// Note that the stage edits the layer in `file`, so the next text replaces it, whichever it is.
    pub(crate) fn is_edited(&self, file: PathBuf) {
        self.edited.borrow_mut().insert(file);
    }
}

fn read_again(stage: &usd::Stage, file: &Path) -> Result<(), SceneRefusal> {
    stage
        .layer(layer_path(file)?)
        .map_err(SceneRefusal::stage)?
        .ok_or(SceneRefusal::NoAddedLayer)?
        .reload(true)
        .map_err(SceneRefusal::stage)?;
    Ok(())
}

/// Reads the layers [`LayersInMemory`] holds from there, and every other file from the disk.
pub(crate) struct ReadsLayersInMemory {
    layers: LayersInMemory,
    files: ar::DefaultResolver,
}

impl ReadsLayersInMemory {
    pub(crate) fn of(layers: &LayersInMemory) -> Self {
        Self {
            layers: layers.clone(),
            files: ar::DefaultResolver::new(),
        }
    }
}

impl ar::Resolver for ReadsLayersInMemory {
    fn open_asset(&self, resolved_path: &ar::ResolvedPath) -> io::Result<Box<dyn ar::Asset>> {
        let file: &Path = resolved_path;
        if let Some(usda) = self.layers.texts.borrow().get(file) {
            return Ok(Box::new(io::Cursor::new(ar::AssetBuffer::Owned(
                usda.clone(),
            ))));
        }
        self.files.open_asset(resolved_path)
    }

    fn create_identifier(&self, asset_path: &str, anchor: Option<&ar::ResolvedPath>) -> String {
        self.files.create_identifier(asset_path, anchor)
    }

    fn resolve(&self, asset_path: &str) -> Option<ar::ResolvedPath> {
        self.files.resolve(asset_path)
    }

    fn resolve_for_new_asset(&self, asset_path: &str) -> Option<ar::ResolvedPath> {
        self.files.resolve_for_new_asset(asset_path)
    }

    fn uri_schemes(&self) -> &[&str] {
        self.files.uri_schemes()
    }

    fn is_context_dependent_path(&self, asset_path: &str) -> bool {
        self.files.is_context_dependent_path(asset_path)
    }

    fn in_memory_identifier<'a>(&self, asset_path: &'a str) -> Cow<'a, str> {
        self.files.in_memory_identifier(asset_path)
    }

    fn modification_timestamp(
        &self,
        asset_path: &str,
        resolved_path: &ar::ResolvedPath,
    ) -> Option<SystemTime> {
        self.files.modification_timestamp(asset_path, resolved_path)
    }

    fn identity(&self) -> String {
        self.files.identity()
    }

    fn cache_id(&self) -> Option<u64> {
        self.files.cache_id()
    }
}
