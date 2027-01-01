// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A stage's files' animation played: the transform operations, `SkelAnimation`s, blend shape
//! weights and cameras' lenses that hold time samples, each set in the wired layer to its value at a
//! time, so everything that reads the stage reads it as the animation has it then.
//!
//! They are written into the stage once something reads that, which most pictures of a scene playing
//! never do: the prims that move are placed, posed and weighed from the values themselves.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use openusd::gf::Mat4d;
use openusd::{usd, vt};

use super::SceneStage;
use super::moved_lenses::is_a_camera;
use crate::gltf_scene_layer::BLEND_SHAPE_WEIGHT_NAMESPACE;
use crate::scene_drawing::blend_shapes::ANIMATED_WEIGHTS;
use crate::scene_drawing::lights_and_camera::LENS_ATTRIBUTES;
use crate::scene_drawing::skinning::JOINTS_ANIMATED_BY;
use crate::scene_drawing::{is_a_transform_operation, matrix_with_the_value, order_of};
use crate::scene_refusal::SceneRefusal;

/// The prim type that holds a skeleton's joints and blend shapes as they are animated.
pub(super) const SKEL_ANIMATION: &str = "SkelAnimation";

/// The attributes of a `SkelAnimation` that animate, all but the names of what they do.
pub(super) const ANIMATED_BY_A_SKEL_ANIMATION: [&str; 4] = [
    JOINTS_ANIMATED_BY[0],
    JOINTS_ANIMATED_BY[1],
    JOINTS_ANIMATED_BY[2],
    ANIMATED_WEIGHTS,
];

/// The time codes a second of a referenced file's animation takes in a stage's added layer, which
/// names no rate of its own and so has USD's.
const TIME_CODES_PER_SECOND_OF_AN_ADDED_OBJECT: f64 = 24.0;

/// The prim of the stage every other is under, which the scene file's own animation is played
/// from.
const THE_WHOLE_SCENE: &str = "/";

/// When a stage's animation starts and ends, in seconds on its file's own time line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnimationSpan {
    pub start: f64,
    pub end: f64,
}

/// One attribute an animation moves.
struct AnimatedAttribute {
    prim: usd::Prim,
    path: String,
    name: String,
    type_name: String,
    /// The attribute's time samples alone, on a stage of their own: the value the animation sets
    /// on the stage it plays on hides them there.
    samples: usd::AttributeQuery,
    /// The value it was set to last, shared with the skeletons and blend shapes it moves.
    set_to: ValuePlayed,
    /// Whether the stage still lacks that value.
    waits: bool,
    /// The matrix of the transform operation it is, by that value, shared with the prims it places.
    matrix: MatrixPlayed,
}

/// The matrix of a transform operation an animation plays or an override layer moves a prim by:
/// `None` while the stage says it.
pub(super) type MatrixPlayed = Rc<Cell<Option<Mat4d>>>;

/// The value an attribute is played to: `None` while the stage says it.
pub(super) type ValuePlayed = Rc<RefCell<Option<vt::Value>>>;

/// Each animation being played, by the prim it is played under.
#[derive(Default)]
pub(super) struct PlayedAnimations {
    of_each_prim: HashMap<String, Vec<AnimatedAttribute>>,
    /// Whether the stage lacks the value of any.
    any_waits: bool,
}

impl PlayedAnimations {
    /// The matrix of each transform operation played, by its prim's path and its name.
    pub(super) fn matrices(&self) -> HashMap<(&str, &str), &MatrixPlayed> {
        (self.of_each_prim.values().flatten())
            .filter(|animated| is_a_transform_operation(&animated.name))
            .map(|animated| ((&*animated.path, &*animated.name), &animated.matrix))
            .collect()
    }

    /// The value of each other attribute played, by its prim's path and its name.
    pub(super) fn values(&self) -> HashMap<(&str, &str), &ValuePlayed> {
        (self.of_each_prim.values().flatten())
            .filter(|animated| !is_a_transform_operation(&animated.name))
            .map(|animated| ((&*animated.path, &*animated.name), &animated.set_to))
            .collect()
    }
}

/// Whether the prim at `path` is `under` or under it.
fn is_under(path: &str, under: &str) -> bool {
    under == THE_WHOLE_SCENE
        || path
            .strip_prefix(under)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

impl SceneStage {
    /// The stage, with everything the animations being played have moved written into it, which may
    /// lack places an override layer moves prims to.
    pub(super) fn stage_but_for_places_waiting(&self) -> Result<&usd::Stage, SceneRefusal> {
        let stage = &self.but_for_what_waits;
        if !self.played_animations.borrow().any_waits {
            return Ok(stage);
        }
        self.edit_into(stage.edit_target_session(), SceneRefusal::NoWiredLayer)?;
        let mut played = self.played_animations.borrow_mut();
        let waiting = (played.of_each_prim.values_mut().flatten()).filter(|each| each.waits);
        for animated in waiting {
            if let Some(value) = &*animated.set_to.borrow() {
                (animated.prim.attribute(animated.name.as_str()))
                    .set(value.clone())
                    .map_err(SceneRefusal::authoring)?;
            }
            animated.waits = false;
        }
        played.any_waits = false;
        Ok(stage)
    }

    /// Each attribute with time samples a renderer draws an animation by, at or under the prim
    /// `under` and under none of `but_not_under`, by its prim and its name.
    fn attributes_with_samples(
        &self,
        under: &str,
        but_not_under: &[String],
    ) -> Result<Vec<(usd::Prim, String)>, SceneRefusal> {
        let mut paths = Vec::new();
        self.stage()?
            .traverse(usd::PrimPredicate::DEFAULT, |path| paths.push(path.clone()))
            .map_err(SceneRefusal::stage)?;
        let mut sampled = Vec::new();
        for path in paths {
            let text = path.to_string();
            if !is_under(&text, under) || but_not_under.iter().any(|other| is_under(&text, other)) {
                continue;
            }
            let prim = self.stage()?.prim(path).map_err(SceneRefusal::stage)?;
            let mut names: Vec<String> = order_of(&prim)?
                .iter()
                .map(|entry| entry.as_str().trim_start_matches("!invert!").to_owned())
                .collect();
            let type_name = prim.type_name().map_err(SceneRefusal::stage)?;
            if type_name.is_some_and(|type_name| type_name.as_str() == SKEL_ANIMATION) {
                names.extend(ANIMATED_BY_A_SKEL_ANIMATION.map(str::to_owned));
            }
            if is_a_camera(&prim)? {
                names.extend(LENS_ATTRIBUTES.map(|(name, _)| name.to_owned()));
            }
            names.extend(
                prim.attributes_in_namespace(&format!("{BLEND_SHAPE_WEIGHT_NAMESPACE}:"))
                    .map_err(SceneRefusal::stage)?
                    .iter()
                    .map(|attribute| attribute.name().to_owned()),
            );
            // A translation and its inverse, as a pivot has, name one operation.
            names.sort();
            names.dedup();
            for name in names {
                let times = prim
                    .attribute(name.as_str())
                    .time_sample_times()
                    .map_err(SceneRefusal::stage)?;
                if !times.is_empty() {
                    sampled.push((prim.clone(), name));
                }
            }
        }
        Ok(sampled)
    }

    /// When the scene file's own animation starts and ends: where the file says, or at its first
    /// and last time samples; `None` for a file that animates nothing a renderer draws.
    pub fn animation_span(&self) -> Result<Option<AnimationSpan>, SceneRefusal> {
        let sampled = self.attributes_with_samples(THE_WHOLE_SCENE, &[])?;
        if sampled.is_empty() {
            return Ok(None);
        }
        let (start, end) = if self.stage()?.has_authored_time_code_range() {
            (
                self.stage()?.start_time_code(),
                self.stage()?.end_time_code(),
            )
        } else {
            let mut span = (f64::INFINITY, f64::NEG_INFINITY);
            for (prim, name) in sampled {
                let times = prim
                    .attribute(name.as_str())
                    .time_sample_times()
                    .map_err(SceneRefusal::stage)?;
                if let (Some(&first), Some(&last)) = (times.first(), times.last()) {
                    span = (span.0.min(first), span.1.max(last));
                }
            }
            span
        };
        let rate = self.stage()?.time_codes_per_second();
        Ok(Some(AnimationSpan {
            start: start / rate,
            end: end.max(start) / rate,
        }))
    }

    /// Set each attribute the animation under the prim `under` moves to its value at `seconds`
    /// on its file's time line, but not those of prims under `but_not_under` or in `driven`,
    /// each `(prim, attribute)`, which a wire drives. `/` plays the scene file's own.
    pub fn play(
        &self,
        under: &str,
        but_not_under: &[String],
        driven: &[(String, String)],
        seconds: f64,
    ) -> Result<(), SceneRefusal> {
        let is_new = !(self.played_animations.borrow().of_each_prim).contains_key(under);
        if is_new {
            let animated = self.animated_attributes(under, but_not_under)?;
            (self.played_animations.borrow_mut().of_each_prim).insert(under.to_owned(), animated);
            // They are placed by what they are played to from now on.
            self.forget_the_moved_prims();
        }
        let rate = if under == THE_WHOLE_SCENE {
            self.but_for_what_waits.time_codes_per_second()
        } else {
            TIME_CODES_PER_SECOND_OF_AN_ADDED_OBJECT
        };
        let time = usd::TimeCode::new(seconds * rate);
        self.edit_into(
            self.but_for_what_waits.edit_target_session(),
            SceneRefusal::NoWiredLayer,
        )?;
        let PlayedAnimations {
            of_each_prim,
            any_waits,
        } = &mut *self.played_animations.borrow_mut();
        for animated in of_each_prim.get_mut(under).into_iter().flatten() {
            if driven
                .iter()
                .any(|(prim, attribute)| *prim == animated.path && *attribute == animated.name)
            {
                // The wire's value is set over it, and letting that go lets this go with it.
                animated.set_to.replace(None);
                animated.waits = false;
                animated.matrix.set(None);
                continue;
            }
            let Some(value): Option<vt::Value> =
                animated.samples.get_at(time).map_err(SceneRefusal::stage)?
            else {
                continue;
            };
            let set_before = animated.set_to.borrow().is_some();
            if animated.set_to.borrow().as_ref() == Some(&value) {
                continue;
            }
            self.note_a_value_set(&animated.path, &animated.name);
            let places = is_a_transform_operation(&animated.name);
            let matrix = if places {
                matrix_with_the_value(&animated.name, &value)?
            } else {
                None
            };
            animated.matrix.set(matrix);
            if set_before && (matrix.is_some() || !places) {
                animated.waits = true;
                *any_waits = true;
            } else {
                // Declared in the wired layer by the first value set over it.
                let attribute = if set_before {
                    animated.prim.attribute(animated.name.as_str())
                } else {
                    animated
                        .prim
                        .create_attribute(animated.name.as_str(), animated.type_name.as_str())
                        .map_err(SceneRefusal::authoring)?
                };
                attribute
                    .set(value.clone())
                    .map_err(SceneRefusal::authoring)?;
                animated.waits = false;
            }
            animated.set_to.replace(Some(value));
        }
        Ok(())
    }

    fn animated_attributes(
        &self,
        under: &str,
        but_not_under: &[String],
    ) -> Result<Vec<AnimatedAttribute>, SceneRefusal> {
        let samples_alone = usd::Stage::builder()
            .in_memory("animation.usda")
            .map_err(SceneRefusal::stage)?;
        let holder = samples_alone
            .define_prim("/Animation")
            .map_err(SceneRefusal::authoring)?;
        let mut animated = Vec::new();
        for (index, (prim, name)) in self
            .attributes_with_samples(under, but_not_under)?
            .into_iter()
            .enumerate()
        {
            let attribute = prim.attribute(name.as_str());
            let (Some(type_name), Some(samples)) = (
                attribute.type_name().map_err(SceneRefusal::stage)?,
                attribute.time_samples().map_err(SceneRefusal::stage)?,
            ) else {
                continue;
            };
            let type_name = type_name.as_str().to_owned();
            let mut alone = holder
                .create_attribute(format!("sampled{index}").as_str(), type_name.as_str())
                .map_err(SceneRefusal::authoring)?;
            for (time, value) in samples {
                alone = alone
                    .set_at(value, usd::TimeCode::new(time))
                    .map_err(SceneRefusal::authoring)?;
            }
            animated.push(AnimatedAttribute {
                path: prim.path().to_string(),
                samples: alone.query(),
                prim,
                name,
                type_name,
                set_to: ValuePlayed::default(),
                waits: false,
                matrix: MatrixPlayed::default(),
            });
        }
        Ok(animated)
    }

    /// Each `(prim, attribute)` the animation played under the prim `under` moves; empty while
    /// none is.
    pub fn attributes_played_under(&self, under: &str) -> Vec<(String, String)> {
        self.played_animations
            .borrow()
            .of_each_prim
            .get(under)
            .into_iter()
            .flatten()
            .map(|animated| (animated.path.clone(), animated.name.clone()))
            .collect()
    }

    /// Stop playing every animation, so what each moves composes from its file again.
    pub fn stop_playing(&self) -> Result<(), SceneRefusal> {
        let played = std::mem::take(&mut *self.played_animations.borrow_mut());
        self.forget_the_moved_prims();
        for animated in played.of_each_prim.into_values().flatten() {
            if animated.set_to.borrow().is_some() {
                self.stop_driving(&animated.path, &animated.name)?;
            }
        }
        Ok(())
    }
}
