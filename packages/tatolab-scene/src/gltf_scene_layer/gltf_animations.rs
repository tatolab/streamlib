// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A glTF file's first animation as USD time samples, which are the values between which USD
//! interpolates as glTF does: a straight line, or the shorter arc for a rotation. A stepped
//! channel is sampled again just before each step, and one along a cubic spline often enough
//! between its keys to follow it.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt::Write as _;

use gltf::animation::util::ReadOutputs;
use gltf::animation::{Interpolation, Property};
use openusd::gf::{Mat4d, Quatf};

use super::{BLEND_SHAPE_WEIGHT_NAMESPACE, UsdaLayer};

/// The time codes a second of the animation takes in the layer.
pub(super) const TIME_CODES_PER_SECOND: f64 = 24.0;

/// How long before a stepped channel's key it still holds the value before, in seconds.
const JUST_BEFORE_A_STEP: f64 = 1e-4;

/// How many times a second a channel along a cubic spline is sampled between its keys.
const SPLINE_SAMPLES_PER_SECOND: f64 = 120.0;

/// One channel of the animation: the values it takes at its keys' times.
#[derive(Debug, Clone)]
struct Channel {
    interpolation: Interpolation,
    /// Whether its values are rotations, which turn the shorter way round.
    turns: bool,
    /// Each key's time, in seconds, ascending.
    times: Vec<f64>,
    /// The numbers of each value.
    width: usize,
    /// Each key's value; on a cubic spline, the tangent into each, the value and the tangent
    /// out of it.
    values: Vec<f32>,
}

impl Channel {
    /// The channel of `times` and `values`, or `None` where they do not match.
    fn new(
        interpolation: Interpolation,
        turns: bool,
        times: Vec<f64>,
        width: usize,
        values: Vec<f32>,
    ) -> Option<Self> {
        let values_per_key = if interpolation == Interpolation::CubicSpline {
            3
        } else {
            1
        };
        let matches = !times.is_empty()
            && width > 0
            && values.len() == times.len() * width * values_per_key
            && times.is_sorted()
            && times.iter().all(|time| time.is_finite());
        matches.then_some(Self {
            interpolation,
            turns,
            times,
            width,
            values,
        })
    }

    /// The `part` of the values of the key `key`, on a cubic spline: 0 the tangent into it, 1
    /// its value and 2 the tangent out of it.
    fn at_key(&self, key: usize, part: usize) -> &[f32] {
        let first = if self.interpolation == Interpolation::CubicSpline {
            (key * 3 + part) * self.width
        } else {
            key * self.width
        };
        &self.values[first..first + self.width]
    }

    /// The channel's value `seconds` into the animation, held before its first key and after its
    /// last.
    fn at(&self, seconds: f64) -> Vec<f32> {
        let after = self.times.partition_point(|&time| time <= seconds);
        if after == 0 {
            return self.at_key(0, 1).to_vec();
        }
        let (key, next) = (after - 1, after);
        if next == self.times.len() || self.interpolation == Interpolation::Step {
            return self.at_key(key, 1).to_vec();
        }
        let span = self.times[next] - self.times[key];
        let along = ((seconds - self.times[key]) / span) as f32;
        let (from, to) = (self.at_key(key, 1), self.at_key(next, 1));
        if self.interpolation == Interpolation::Linear {
            if self.turns {
                let quaternion =
                    |value: &[f32]| Quatf::from([value[3], value[0], value[1], value[2]]);
                let turned = quaternion(from).slerp(quaternion(to), f64::from(along));
                return vec![turned.x, turned.y, turned.z, turned.w];
            }
            return from
                .iter()
                .zip(to)
                .map(|(from, to)| from + (to - from) * along)
                .collect();
        }
        let (squared, cubed) = (along * along, along * along * along);
        let span = span as f32;
        let (leaving, arriving) = (self.at_key(key, 2), self.at_key(next, 0));
        let mut value: Vec<f32> = (0..self.width)
            .map(|index| {
                (2.0 * cubed - 3.0 * squared + 1.0) * from[index]
                    + (cubed - 2.0 * squared + along) * span * leaving[index]
                    + (3.0 * squared - 2.0 * cubed) * to[index]
                    + (cubed - squared) * span * arriving[index]
            })
            .collect();
        if self.turns {
            let length = value.iter().map(|part| part * part).sum::<f32>().sqrt();
            if length > 0.0 {
                value.iter_mut().for_each(|part| *part /= length);
            }
        }
        value
    }

    /// The times, in seconds, between whose values USD's interpolation follows the channel.
    fn sample_times(&self) -> Vec<f64> {
        let mut times = self.times.clone();
        for pair in self.times.windows(2) {
            let (from, to) = (pair[0], pair[1]);
            match self.interpolation {
                Interpolation::Linear => {}
                Interpolation::Step => times.push(from.max(to - JUST_BEFORE_A_STEP)),
                Interpolation::CubicSpline => {
                    let steps = ((to - from) * SPLINE_SAMPLES_PER_SECOND).ceil().max(1.0);
                    times.extend(
                        (1..steps as usize).map(|step| from + (to - from) * step as f64 / steps),
                    );
                }
            }
        }
        in_order(times)
    }
}

/// `times` ascending, each once.
fn in_order(mut times: Vec<f64>) -> Vec<f64> {
    times.sort_by(f64::total_cmp);
    times.dedup();
    times
}

/// The channels that move one node.
#[derive(Debug, Clone, Default)]
struct NodeChannels {
    translation: Option<Channel>,
    rotation: Option<Channel>,
    scale: Option<Channel>,
    weights: Option<Channel>,
}

impl NodeChannels {
    fn of_its_transform(&self) -> impl Iterator<Item = &Channel> {
        [&self.translation, &self.rotation, &self.scale]
            .into_iter()
            .flatten()
    }
}

/// A translation, a rotation as glTF writes it (`x`, `y`, `z`, `w`) and a scale.
pub(super) type Parts = ([f32; 3], [f32; 4], [f32; 3]);

/// The channels of a file's first animation, by the node each moves.
#[derive(Debug, Default)]
pub(super) struct Animation {
    channels: HashMap<usize, NodeChannels>,
}

impl Animation {
    /// The first animation of `document`, moving nothing where it has none. A channel whose keys
    /// and values do not match, or that moves something other than a node, moves nothing.
    pub(super) fn first_of(document: &gltf::Document, buffers: &[Cow<'_, [u8]>]) -> Self {
        let mut animation = Self::default();
        let Some(first) = document.animations().next() else {
            return animation;
        };
        for channel in first.channels() {
            let reader = channel.reader(|buffer| buffers.get(buffer.index()).map(|bytes| &**bytes));
            let (Some(times), Some(values)) = (reader.read_inputs(), reader.read_outputs()) else {
                continue;
            };
            let times: Vec<f64> = times.map(f64::from).collect();
            let interpolation = channel.sampler().interpolation();
            let (width, values): (usize, Vec<f32>) = match values {
                ReadOutputs::Translations(values) | ReadOutputs::Scales(values) => {
                    (3, values.flatten().collect())
                }
                ReadOutputs::Rotations(values) => (4, values.into_f32().flatten().collect()),
                ReadOutputs::MorphTargetWeights(values) => {
                    let values: Vec<f32> = values.into_f32().collect();
                    let per_key = if interpolation == Interpolation::CubicSpline {
                        3
                    } else {
                        1
                    };
                    (values.len() / (times.len() * per_key).max(1), values)
                }
            };
            let property = channel.target().property();
            let turns = property == Property::Rotation;
            let read = Channel::new(interpolation, turns, times, width, values);
            let moved = animation
                .channels
                .entry(channel.target().node().index())
                .or_default();
            match property {
                Property::Translation => moved.translation = read,
                Property::Rotation => moved.rotation = read,
                Property::Scale => moved.scale = read,
                Property::MorphTargetWeights => moved.weights = read,
            }
        }
        animation
    }

    /// How long the animation is, in seconds, from 0 to its last key; `None` where nothing
    /// moves.
    pub(super) fn length(&self) -> Option<f64> {
        self.channels
            .values()
            .flat_map(|node| node.of_its_transform().chain(&node.weights))
            .filter_map(|channel| channel.times.last().copied())
            .reduce(f64::max)
    }

    /// Whether the animation moves, turns or scales the node `node` itself.
    pub(super) fn places(&self, node: usize) -> bool {
        self.channels
            .get(&node)
            .is_some_and(|channels| channels.of_its_transform().next().is_some())
    }

    /// The times, in seconds, `nodes` are to be sampled at together to be placed as the animation
    /// places them.
    pub(super) fn times_placing(&self, nodes: impl IntoIterator<Item = usize>) -> Vec<f64> {
        in_order(
            nodes
                .into_iter()
                .filter_map(|node| self.channels.get(&node))
                .flat_map(NodeChannels::of_its_transform)
                .flat_map(Channel::sample_times)
                .collect(),
        )
    }

    /// `node`'s own translation, rotation and scale `seconds` into the animation.
    pub(super) fn parts_at(&self, node: &gltf::Node, seconds: f64) -> Parts {
        let (mut translation, mut rotation, mut scale) = node.transform().decomposed();
        if let Some(channels) = self.channels.get(&node.index()) {
            let take = |channel: &Option<Channel>, into: &mut [f32]| {
                if let Some(channel) = channel {
                    into.copy_from_slice(&channel.at(seconds));
                }
            };
            take(&channels.translation, &mut translation);
            take(&channels.rotation, &mut rotation);
            take(&channels.scale, &mut scale);
        }
        (translation, rotation, scale)
    }
}

/// The matrix `parts` place by, multiplying a row.
pub(super) fn matrix_of(([x, y, z], rotation, scale): Parts) -> Mat4d {
    let [qx, qy, qz, qw] = rotation;
    Mat4d::scale(scale.map(f64::from))
        * Mat4d::from_quat(Quatf::from([qw, qx, qy, qz]))
        * Mat4d::translation([x, y, z].map(f64::from))
}

/// The translation, rotation and scale `matrix` places by, where it holds no shear.
pub(super) fn parts_of(matrix: Mat4d) -> Parts {
    let rows = matrix.0;
    let row = |index: usize| [rows[index * 4], rows[index * 4 + 1], rows[index * 4 + 2]];
    let mut lengths = [0, 1, 2].map(|index| {
        row(index)
            .iter()
            .map(|part| part * part)
            .sum::<f64>()
            .sqrt()
    });
    if matrix.determinant3() < 0.0 {
        lengths[0] = -lengths[0];
    }
    let unscaled =
        Mat4d::scale(lengths.map(|length| if length == 0.0 { 0.0 } else { 1.0 / length })) * matrix;
    let turned = unscaled.extract_rotation_quat();
    (
        [rows[12], rows[13], rows[14]].map(|part| part as f32),
        [turned.x, turned.y, turned.z, turned.w].map(|part| part as f32),
        lengths.map(|length| length as f32),
    )
}

/// `(w, x, y, z)`, as USD writes a quaternion whose parts glTF writes `x`, `y`, `z`, `w`.
pub(super) fn quaternion(text: &mut String, [x, y, z, w]: [f32; 4]) {
    let _ = write!(text, "({w}, {x}, {y}, {z})");
}

pub(super) fn triple(text: &mut String, [x, y, z]: [f32; 3]) {
    let _ = write!(text, "({x}, {y}, {z})");
}

/// Whether anything a renderer draws is at `node` or under it, down to `deepest` levels.
pub(super) fn holds_something_drawn(node: &gltf::Node, deepest: usize) -> bool {
    node.mesh().is_some()
        || node.camera().is_some()
        || node.light().is_some()
        || (deepest > 0
            && node
                .children()
                .any(|child| holds_something_drawn(&child, deepest - 1)))
}

impl UsdaLayer {
    /// One property's time samples at `depth`: the value `value` writes at each of `seconds`.
    pub(super) fn time_samples(
        &mut self,
        depth: usize,
        declaration: &str,
        seconds: &[f64],
        mut value: impl FnMut(&mut String, f64),
    ) {
        self.line(depth, format_args!("{declaration}.timeSamples = {{"));
        for &at in seconds {
            let _ = write!(self.text, "{}: ", at * TIME_CODES_PER_SECOND);
            value(&mut self.text, at);
            self.text.push_str(",\n");
        }
        self.line(depth, "}");
    }

    /// The transform of `node`, which the file's animation moves, at `depth`: its translation,
    /// rotation and scale as the file rests, and each through the animation.
    pub(super) fn write_animated_transform(&mut self, node: &gltf::Node, depth: usize) {
        let animation = std::mem::take(&mut self.animation);
        let seconds = animation.times_placing([node.index()]);
        let (translation, rotation, scale) = node.transform().decomposed();
        let mut at_rest = |declaration: &str, write: &dyn Fn(&mut String)| {
            let mut value = String::new();
            write(&mut value);
            self.line(depth, format_args!("{declaration} = {value}"));
        };
        at_rest("float3 xformOp:translate", &|text| {
            triple(text, translation)
        });
        at_rest("quatf xformOp:orient", &|text| quaternion(text, rotation));
        at_rest("float3 xformOp:scale", &|text| triple(text, scale));
        self.time_samples(depth, "float3 xformOp:translate", &seconds, |text, at| {
            triple(text, animation.parts_at(node, at).0);
        });
        self.time_samples(depth, "quatf xformOp:orient", &seconds, |text, at| {
            quaternion(text, animation.parts_at(node, at).1);
        });
        self.time_samples(depth, "float3 xformOp:scale", &seconds, |text, at| {
            triple(text, animation.parts_at(node, at).2);
        });
        self.line(
            depth,
            "uniform token[] xformOpOrder = [\"xformOp:translate\", \"xformOp:orient\", \"xformOp:scale\"]",
        );
        self.animation = animation;
    }

    /// The weight of each of the morph targets `names` of the node `node` through the file's
    /// animation, at `depth`, where it weighs them.
    pub(super) fn write_animated_weights(&mut self, node: usize, names: &[String], depth: usize) {
        let weights = self
            .animation
            .channels
            .get(&node)
            .and_then(|channels| channels.weights.clone());
        let Some(weights) = weights.filter(|weights| weights.width == names.len()) else {
            return;
        };
        let seconds = weights.sample_times();
        for (index, name) in names.iter().enumerate() {
            let declaration = format!("float {BLEND_SHAPE_WEIGHT_NAMESPACE}:{name}");
            self.time_samples(depth, &declaration, &seconds, |text, at| {
                let _ = write!(text, "{}", weights.at(at)[index]);
            });
        }
    }
}
