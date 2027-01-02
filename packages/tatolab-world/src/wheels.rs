// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The wheels a body rolls on, each on a spring of its own that finds the ground beneath it.

use rapier3d::control::{DynamicRayCastVehicleController, Wheel, WheelTuning};
use rapier3d::prelude::{
    BroadPhaseBvh, Collider, MassProperties, PhysicsWorld, QueryFilter, Real, RigidBodyHandle,
    Rotation, Shape, Vector,
};
use serde::{Deserialize, Serialize};

/// How many times a second a body bobs on its springs, and how much of a bob is lost in each, 1
/// for all of it.
const BOBS_PER_SECOND: Real = 1.8;
const BOB_LOST: Real = 0.45;

/// How hard a tire holds for each unit of its body's friction.
const TIRE_GRIP_PER_FRICTION: Real = 2.4;

/// How hard the frame of a body on wheels rubs for each unit of its friction: little, so it slides
/// off what it drove onto rather than hanging there with its wheels in the air.
pub(crate) const FRAME_RUB_PER_FRICTION: Real = 0.2;

/// How much of the driving force its tires do not pass on a body still pushes with while its frame
/// lies on something, as though it clawed at that: enough to slide it off.
const CLAWS_OFF_THE_GROUND: Real = 0.5;

/// How much of a contact pushes up, 1 for all of it, where a body lies on what it touches.
const HOLDS_UP: Real = 0.5;

/// A wheel as it is put on a body: where its middle is from the body's middle, along the body's
/// own axes, and its radius.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NewWheel {
    pub middle: [f64; 3],
    pub radius: f64,
}

/// How a wheel stands against its body, along the body's own axes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WheelOnItsBody {
    /// Where its middle is from the body's.
    pub middle: [f64; 3],
    /// How it has steered and rolled since it was put on, a quaternion's x, y, z and w.
    pub turn: [f64; 4],
}

/// What moves of one wheel.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
struct Stance {
    spring_length: Real,
    steered: Real,
    rolled: Real,
}

impl Stance {
    fn between(self, other: Self, fraction: Real) -> Self {
        let between = |one: Real, another: Real| one + (another - one) * fraction;
        Self {
            spring_length: between(self.spring_length, other.spring_length),
            steered: between(self.steered, other.steered),
            rolled: between(self.rolled, other.rolled),
        }
    }
}

/// The wheels of one body and how they are driven.
#[derive(Serialize, Deserialize)]
pub(crate) struct Wheels {
    vehicle: DynamicRayCastVehicleController,
    /// The way the body faces along its own axes, and what a wheel turns about as it rolls.
    facing: Vector,
    axle: Vector,
    /// How high the wheels' middles are, from the body's.
    middles_height: Real,
    /// Which wheels steer: those ahead of the middle of them all.
    steers: Vec<bool>,
    now: Vec<Stance>,
    a_step_ago: Vec<Stance>,
    /// How well the tires grip, before what they stand on is counted.
    friction: Real,
    /// What the rules ask of them, until they ask again.
    force: Real,
    brake: Real,
}

impl Wheels {
    /// `wheels` of a body that faces `facing` along its own axes, its springs resting where the
    /// wheels are against a `gravity` this strong.
    pub(crate) fn of(
        body: RigidBodyHandle,
        facing: Vector,
        wheels: &[(Vector, Real)],
        gravity: Real,
        friction: Real,
    ) -> Self {
        let count = wheels.len() as Real;
        let around_a_bob = std::f32::consts::TAU * BOBS_PER_SECOND;
        // Rapier's stiffness and damping are for each unit of the body's mass.
        let stiffness = around_a_bob * around_a_bob / count;
        let damping = 2.0 * BOB_LOST * around_a_bob / count;
        let axle = facing.cross(Vector::Y);
        let middle = wheels.iter().map(|(at, _)| at.dot(facing)).sum::<Real>() / count;
        let mut vehicle = DynamicRayCastVehicleController::new(body);
        let mut now = Vec::new();
        for &(at, radius) in wheels {
            let tuning = WheelTuning {
                suspension_stiffness: stiffness,
                suspension_compression: damping,
                suspension_damping: damping,
                max_suspension_travel: radius,
                side_friction_stiffness: 1.0,
                friction_slip: friction * TIRE_GRIP_PER_FRICTION,
                max_suspension_force: Real::MAX,
            };
            vehicle.add_wheel(
                at + Vector::Y * radius,
                -Vector::Y,
                axle,
                radius,
                radius,
                &tuning,
            );
            now.push(Stance {
                spring_length: radius,
                steered: 0.0,
                rolled: 0.0,
            });
        }
        let mut resting = Self {
            vehicle,
            facing,
            axle,
            middles_height: wheels.iter().map(|(at, _)| at.y).sum::<Real>() / count,
            steers: wheels
                .iter()
                .map(|(at, _)| at.dot(facing) > middle)
                .collect(),
            a_step_ago: now.clone(),
            now,
            friction,
            force: 0.0,
            brake: 0.0,
        };
        resting.rest_against(gravity);
        resting
    }

    /// Set the springs to hold the wheels where they were put on against a `gravity` this strong.
    pub(crate) fn rest_against(&mut self, gravity: Real) {
        let around_a_bob = std::f32::consts::TAU * BOBS_PER_SECOND;
        let sag = gravity / (around_a_bob * around_a_bob);
        for wheel in self.vehicle.wheels_mut() {
            wheel.suspension_rest_length = wheel.radius + sag;
            wheel.max_suspension_travel = wheel.radius + sag;
        }
    }

    pub(crate) fn grip_as(&mut self, friction: Real) {
        self.friction = friction;
    }

    /// Push the body on by `force` and hold it back by `brake`, shared by the wheels on the
    /// ground, with the front ones turned `steer` radians to the right.
    pub(crate) fn drive(&mut self, force: Real, steer: Real, brake: Real) {
        (self.force, self.brake) = (force, brake);
        for (wheel, steers) in self.vehicle.wheels_mut().iter_mut().zip(&self.steers) {
            // Rapier steers to the left.
            wheel.steering = if *steers { -steer } else { 0.0 };
        }
    }

    /// What drives the wheels and what brakes them for a step: a wheel that is driven does not brake
    /// in Rapier, so only what is left of the two together acts.
    fn force_and_brake(&self, physics: &PhysicsWorld) -> (Real, Real) {
        let ahead = (physics.bodies.get(self.vehicle.chassis)).map_or(0.0, |body| {
            body.linvel().dot(body.position().rotation * self.facing)
        });
        if self.brake <= 0.0 {
            (self.force, 0.0)
        } else if self.force * ahead < 0.0 {
            (0.0, self.brake + self.force.abs())
        } else if self.force.abs() > self.brake {
            (self.force - self.brake.copysign(self.force), 0.0)
        } else {
            (0.0, self.brake - self.force.abs())
        }
    }

    /// Push the body by its springs and tires for the step about to be taken, over the ground
    /// `places` finds, or the last step of `physics` left.
    pub(crate) fn push_the_body(
        &mut self,
        physics: &mut PhysicsWorld,
        places: Option<&BroadPhaseBvh>,
    ) {
        let step = physics.integration_parameters.dt;
        let each = 1.0 / self.now.len() as Real;
        let (force, brake) = self.force_and_brake(physics);
        for wheel in self.vehicle.wheels_mut() {
            wheel.engine_force = force * each;
            wheel.brake = brake * each * step;
            // As two bodies that rub do, a tire and the ground grip by the mean of their frictions.
            let ground = wheel.raycast_info().ground_object;
            let ground = ground.and_then(|ground| physics.colliders.get(ground));
            let rubs = ground.map_or(self.friction, Collider::friction);
            wheel.friction_slip = 0.5 * (self.friction + rubs) * TIRE_GRIP_PER_FRICTION;
        }
        let not_itself = QueryFilter::default().exclude_rigid_body(self.vehicle.chassis);
        self.vehicle.update_vehicle(
            step,
            places
                .unwrap_or(&physics.broad_phase)
                .as_query_pipeline_mut(
                    physics.narrow_phase.query_dispatcher(),
                    &mut physics.bodies,
                    &mut physics.colliders,
                    not_itself,
                ),
        );
        self.claw_off_what_the_frame_lies_on(physics, force * each);
        self.a_step_ago.clone_from(&self.now);
        for (index, wheel) in self.vehicle.wheels_mut().iter_mut().enumerate() {
            // Whole turns are taken off, so a wheel that has rolled far still turns smoothly.
            let whole_turns = (wheel.rotation / std::f32::consts::TAU).trunc();
            wheel.rotation -= whole_turns * std::f32::consts::TAU;
            self.a_step_ago[index].rolled -= whole_turns * std::f32::consts::TAU;
            self.now[index] = Stance {
                spring_length: wheel.raycast_info().suspension_length,
                steered: wheel.steering,
                rolled: wheel.rotation,
            };
        }
    }

    /// Push the body on with what its tires do not pass on of `each_wheels_force`, where its frame
    /// lies on something rather than in the air or on its roof.
    fn claw_off_what_the_frame_lies_on(&self, physics: &mut PhysicsWorld, each_wheels_force: Real) {
        let not_passed_on = |wheel: &Wheel| {
            // The spring of a wheel off the ground presses with nothing.
            let grip = wheel.wheel_suspension_force * wheel.friction_slip;
            (each_wheels_force.abs() - grip).max(0.0)
        };
        let clawing = self
            .vehicle
            .wheels()
            .iter()
            .map(not_passed_on)
            .sum::<Real>();
        let up = -physics.gravity.normalize_or_zero();
        let Some(frame) = physics.bodies.get(self.vehicle.chassis) else {
            return;
        };
        let stands = frame.position().rotation * Vector::Y;
        if clawing == 0.0 || stands.dot(up) < HOLDS_UP {
            return;
        }
        let ahead = frame.position().rotation * self.facing;
        let lies_on_something = frame.colliders().iter().any(|&its_own| {
            physics
                .narrow_phase
                .contact_pairs_with(its_own)
                .any(|pair| {
                    // A contact's normal points away from the pair's first collider.
                    let towards_it = if pair.collider1 == its_own { -1.0 } else { 1.0 };
                    pair.solver_manifolds().iter().any(|manifold| {
                        !manifold.data.solver_contacts.is_empty()
                            && towards_it * manifold.data.normal.dot(up) > HOLDS_UP
                    })
                })
        });
        let step = physics.integration_parameters.dt;
        let push = clawing.copysign(each_wheels_force) * CLAWS_OFF_THE_GROUND * step;
        if lies_on_something && let Some(frame) = physics.bodies.get_mut(self.vehicle.chassis) {
            frame.apply_impulse(ahead * push, true);
        }
    }

    /// How each wheel stands `fraction` of the way from a step ago to now.
    pub(crate) fn between_steps(&self, fraction: Real) -> Vec<WheelOnItsBody> {
        self.vehicle
            .wheels()
            .iter()
            .zip(self.a_step_ago.iter().zip(&self.now))
            .map(|(wheel, (before, now))| {
                let stance = before.between(*now, fraction);
                let middle = wheel.chassis_connection_point_cs - Vector::Y * stance.spring_length;
                let turn = Rotation::from_axis_angle(Vector::Y, stance.steered)
                    * Rotation::from_axis_angle(self.axle, -stance.rolled);
                WheelOnItsBody {
                    middle: middle.to_array().map(f64::from),
                    turn: turn.to_array().map(f64::from),
                }
            })
            .collect()
    }

    /// A `mass` of a body of this `shape`, most of it as low as the wheels' middles, as the engine
    /// and the frame of a car are.
    pub(crate) fn weight_of(&self, shape: &dyn Shape, mass: Real) -> MassProperties {
        let mut weight = shape.mass_properties(1.0);
        weight.set_mass(mass, true);
        weight.local_com = Vector::Y * self.middles_height;
        weight
    }
}
