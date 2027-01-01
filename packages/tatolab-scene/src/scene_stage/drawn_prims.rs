// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The prims of a stage its drawings draw, kept from one drawing to the next, so a move of a prim
//! reads what it holds that stands somewhere and none of the rest, such as its materials.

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

    fn holds(&self, path: &str) -> bool {
        self.at_or_under(path).next().is_some()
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

    /// Find the prims drawn again where one of those at `paths` is not among them.
    pub(super) fn forget_the_drawn_prims_without(&self, paths: &[String]) {
        let holds_them = |drawn: &Rc<DrawnPrims>| paths.iter().all(|path| drawn.holds(path));
        if !self.drawn_prims.borrow().as_ref().is_some_and(holds_them) {
            self.forget_the_drawn_prims();
        }
    }
}
