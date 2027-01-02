// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The prims of a stage its drawings draw, kept from one drawing to the next, so a move of a prim
//! reads what it holds that stands somewhere and none of the rest, such as its materials.

use std::collections::HashSet;
use std::rc::Rc;

use openusd::usd;

use super::SceneStage;
use crate::scene_drawing::{PrimDrawn, is_at_or_under, prims_drawn};
use crate::scene_refusal::SceneRefusal;

/// The prims drawn, by their paths.
pub(super) struct DrawnPrims(Vec<PrimDrawn>);

impl DrawnPrims {
    pub(super) fn of(mut drawn: Vec<PrimDrawn>) -> Self {
        drawn.sort_unstable_by(|one, other| one.path.as_str().cmp(other.path.as_str()));
        Self(drawn)
    }

    /// Each at or under the prim at `path`.
    pub(super) fn at_or_under<'a>(&'a self, path: &'a str) -> impl Iterator<Item = &'a PrimDrawn> {
        let first = (self.0).partition_point(|drawn| drawn.path.as_str() < path);
        // No character of a prim's name sorts before the slash, so they are next to each other.
        (self.0[first..].iter()).take_while(move |drawn| is_at_or_under(drawn.path.as_str(), path))
    }

    /// Whether those drawn under the prim `added_under` at the root are `prims`, each a path and its type.
    fn are_under(&self, added_under: &str, prims: &[(&str, &str)]) -> bool {
        let added = format!("/{added_under}");
        let drawn: HashSet<(&str, &str)> = (self.at_or_under(&added))
            .map(|drawn| (drawn.path.as_str(), drawn.type_name.as_str()))
            .collect();
        drawn == prims.iter().copied().collect()
    }
}

impl SceneStage {
    /// The prims of `stage`, this one, its drawings draw.
    pub(super) fn drawn_prims_of(
        &self,
        stage: &usd::Stage,
    ) -> Result<Rc<DrawnPrims>, SceneRefusal> {
        if let Some(drawn) = &*self.drawn_prims.borrow() {
            return Ok(Rc::clone(drawn));
        }
        let drawn = Rc::new(DrawnPrims::of(prims_drawn(stage)?));
        self.drawn_prims.replace(Some(Rc::clone(&drawn)));
        Ok(drawn)
    }

    /// Find the prims drawn again, after an edit that may add, take, hide or show any.
    pub(super) fn forget_the_drawn_prims(&self) {
        self.drawn_prims.replace(None);
    }

    /// Find the prims drawn again where those nodes add under the prim `added_under` at the root are others than
    /// `prims`, each a path and its type.
    pub(super) fn forget_the_drawn_prims_unless_they_add(
        &self,
        added_under: &str,
        prims: &[(&str, &str)],
    ) {
        let add_them = |drawn: &Rc<DrawnPrims>| drawn.are_under(added_under, prims);
        if !self.drawn_prims.borrow().as_ref().is_some_and(add_them) {
            self.forget_the_drawn_prims();
        }
    }
}
