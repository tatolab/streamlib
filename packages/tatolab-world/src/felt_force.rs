// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The force a body feels, as an accelerometer fixed to it reads.

use std::collections::VecDeque;

use rapier3d::prelude::{Real, Vector};
use serde::{Deserialize, Serialize};

/// The change of speed each second that weighs as much as standing on Earth does, in meters.
const ONE_G: Real = 9.81;

/// How long a force is taken over. A crash stops a body in a single step, as nothing in the world
/// gives way, and what gives way in a real one takes about this long.
const SECONDS_TAKEN_OVER: Real = 0.05;

/// What a body has felt over the last steps: every change of its speed but the one gravity makes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct FeltForce {
    velocity_a_step_ago: Vector,
    felt_in_each_step: VecDeque<Vector>,
}

impl FeltForce {
    pub(crate) fn of_a_body_at(velocity: Vector) -> Self {
        Self {
            velocity_a_step_ago: velocity,
            felt_in_each_step: VecDeque::new(),
        }
    }

    /// Go on from a `change` of speed the body was given without a push.
    pub(crate) fn given_a_change(&mut self, change: Vector) {
        self.velocity_a_step_ago += change;
    }

    /// Take up a step of `seconds` that left the body at `velocity`, pulled by `gravity`.
    pub(crate) fn take_up(&mut self, velocity: Vector, gravity: Vector, seconds: Real) {
        let steps = (SECONDS_TAKEN_OVER / seconds).round().max(1.0) as usize;
        while self.felt_in_each_step.len() >= steps {
            self.felt_in_each_step.pop_front();
        }
        self.felt_in_each_step
            .push_back(velocity - self.velocity_a_step_ago - gravity * seconds);
        self.velocity_a_step_ago = velocity;
    }

    /// How many g the body feels, each step having taken `seconds`.
    pub(crate) fn in_g(&self, seconds: Real) -> f64 {
        let steps = self.felt_in_each_step.len().max(1) as Real;
        let felt: Vector = self.felt_in_each_step.iter().copied().sum();
        f64::from(felt.length() / (steps * seconds * ONE_G))
    }
}
