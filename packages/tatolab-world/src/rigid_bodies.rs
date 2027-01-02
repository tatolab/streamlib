// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The bodies of one world, moved and collided a whole step at a time by Rapier.

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

use rapier3d::parry::query::ShapeCastOptions;
use rapier3d::prelude::{
    ActiveCollisionTypes, ActiveEvents, Ball, BroadPhaseBvh, CoefficientCombineRule, Collider,
    ColliderBuilder, ColliderHandle, ColliderSet, CollisionEvent, ContactPair, EventHandler,
    PhysicsWorld, Pose, QueryFilter, Real, RigidBody, RigidBodyActivation, RigidBodyBuilder,
    RigidBodyHandle, RigidBodySet, RigidBodyType, Rotation, SoftBodySet, SoftBodyTearEvent,
    TriMeshFlags, Vector,
};
use serde::{Deserialize, Serialize};

use crate::felt_force::FeltForce;
use crate::wheels::{FRAME_RUB_PER_FRICTION, NewWheel, WheelOnItsBody, Wheels};

/// Why the world does not take what it is asked.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WorldRefusal {
    #[error("the world has no body named {0:?}")]
    NoSuchBody(String),
    #[error("the world already has a body named {0:?}")]
    BodyNamedTwice(String),
    #[error("{0} holds a number that is not finite")]
    NotFinite(&'static str),
    #[error("{0} is not more than 0")]
    NotMoreThanZero(&'static str),
    #[error("{0} is below 0")]
    BelowZero(&'static str),
    #[error("{0:?} is not moved by physics, so it has no speed to change; place it instead")]
    NotMovedByPhysics(String),
    #[error("{0:?} has no wheels to drive. To fix: name them in the Body's `wheels`")]
    NoWheels(String),
    #[error("a body on wheels faces a way across its own Y, not along it")]
    FacesNowhere,
    #[error("{0:?} collides as a mesh, which physics does not move. To fix: give it another shape")]
    MeshMovedByPhysics(String),
    #[error("it holds no triangle to collide as")]
    NoTriangles,
    #[error("the world cannot be saved: {0}")]
    NotSaved(String),
    #[error("the saved world does not read: {0}")]
    SaveDoesNotRead(String),
}

/// What moves a body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MovedBy {
    /// Nothing: it stands where it is, and others collide with it.
    Nothing,
    /// Gravity, pushes and what it collides with.
    Physics,
    /// Only what it is told, pushing others out of its way.
    Rules,
}

/// The shape a body collides as, in its own space, around its middle.
#[derive(Debug, Clone, PartialEq)]
pub enum BodyShape {
    /// A box, by how long it is along each axis.
    Box([f64; 3]),
    Sphere {
        radius: f64,
    },
    /// A rod along its own Y with round ends, `height` long from end to end.
    Capsule {
        radius: f64,
        height: f64,
    },
    /// Triangles by their corners, such as a road with its curbs. They are a skin with nothing in
    /// it, so physics moves none.
    Triangles(Vec<[[f32; 3]; 3]>),
}

/// Where a body's middle is and how it is turned, the turn a quaternion's x, y, z and w.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlacedAt {
    pub position: [f64; 3],
    pub turn: [f64; 4],
}

/// A body as it is added.
#[derive(Debug, Clone, PartialEq)]
pub struct NewBody {
    pub name: String,
    pub moved_by: MovedBy,
    pub shape: BodyShape,
    pub at: PlacedAt,
    pub mass: f64,
    pub friction: f64,
    pub bounce: f64,
}

/// Two bodies that came to touch in the last step, named in the world's order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hit {
    pub first: String,
    pub second: String,
    /// How hard they pushed each other apart over the step, as a mass times a speed: 0 where
    /// physics moves neither.
    pub impulse: f64,
}

/// A body the world knows by its name.
#[derive(Serialize, Deserialize)]
struct NamedBody {
    body: RigidBodyHandle,
    collider: ColliderHandle,
    /// Where it was a step ago, to draw it between that and where it is.
    placed_a_step_ago: Pose,
    felt: FeltForce,
    wheels: Option<Wheels>,
}

/// The state of a world, which a save holds whole.
#[derive(Serialize, Deserialize)]
struct WorldAtAStep {
    physics: PhysicsWorld,
    bodies_by_name: BTreeMap<String, NamedBody>,
    /// Each pair of bodies that has come to touch and not yet pushed.
    touching_without_a_push: Vec<(ColliderHandle, ColliderHandle)>,
    hits_of_the_last_step: Vec<Hit>,
    steps_taken: u64,
}

/// The bodies of one world. The same bodies, told the same at the same steps, end in the same
/// state on every machine, however many steps are taken at once.
pub struct RigidBodies {
    now: WorldAtAStep,
}

/// The pairs of colliders that started to touch, in the order Rapier finds them.
#[derive(Default)]
struct PairsThatStartedToTouch(Mutex<Vec<(ColliderHandle, ColliderHandle)>>);

impl EventHandler for PairsThatStartedToTouch {
    fn handle_collision_event(
        &self,
        _bodies: &RigidBodySet,
        _colliders: &ColliderSet,
        event: CollisionEvent,
        _contact_pair: Option<&ContactPair>,
    ) {
        if let CollisionEvent::Started(first, second, _) = event
            && let Ok(mut pairs) = self.0.lock()
        {
            pairs.push((first, second));
        }
    }

    fn handle_contact_force_event(
        &self,
        _dt: Real,
        _bodies: &RigidBodySet,
        _colliders: &ColliderSet,
        _contact_pair: &ContactPair,
        _total_force_magnitude: Real,
    ) {
    }

    fn handle_soft_body_tear_event(&self, _bodies: &SoftBodySet, _event: &SoftBodyTearEvent) {}
}

impl RigidBodies {
    /// A world with no bodies, which takes `steps_per_second` steps for each second of its own
    /// time and pulls its bodies by `gravity`, a change of speed each second.
    pub fn new(steps_per_second: u32, gravity: [f64; 3]) -> Result<Self, WorldRefusal> {
        if steps_per_second == 0 {
            return Err(WorldRefusal::NotMoreThanZero("`steps_per_second`"));
        }
        let mut physics = PhysicsWorld::new();
        physics.gravity = finite_vector("`gravity`", gravity)?;
        physics.integration_parameters.dt = (1.0 / f64::from(steps_per_second)) as Real;
        Ok(Self {
            now: WorldAtAStep {
                physics,
                bodies_by_name: BTreeMap::new(),
                touching_without_a_push: Vec::new(),
                hits_of_the_last_step: Vec::new(),
                steps_taken: 0,
            },
        })
    }

    /// Pull the bodies by `gravity` from the next step on, waking those at rest.
    pub fn set_gravity(&mut self, gravity: [f64; 3]) -> Result<(), WorldRefusal> {
        self.now.physics.gravity = finite_vector("`gravity`", gravity)?;
        for (_, body) in self.now.physics.bodies.iter_mut() {
            body.wake_up(true);
        }
        let strength = self.now.physics.gravity.length();
        let on_wheels = self.now.bodies_by_name.values_mut();
        for wheels in on_wheels.filter_map(|named| named.wheels.as_mut()) {
            wheels.rest_against(strength);
        }
        Ok(())
    }

    pub fn add(&mut self, body: &NewBody) -> Result<(), WorldRefusal> {
        if self.now.bodies_by_name.contains_key(&body.name) {
            return Err(WorldRefusal::BodyNamedTwice(body.name.clone()));
        }
        if body.moved_by == MovedBy::Physics && matches!(body.shape, BodyShape::Triangles(_)) {
            return Err(WorldRefusal::MeshMovedByPhysics(body.name.clone()));
        }
        let at = pose_of(&body.at)?;
        let builder = match body.moved_by {
            MovedBy::Nothing => RigidBodyBuilder::fixed(),
            // A small fast body is swept along its way, so it passes through nothing in one step.
            MovedBy::Physics => RigidBodyBuilder::dynamic().ccd_enabled(true),
            MovedBy::Rules => RigidBodyBuilder::kinematic_position_based(),
        };
        let mass = more_than_zero("`mass`", body.mass)?;
        let collider = collider_of(&body.shape)?
            .mass(mass_as_moved(body.moved_by == MovedBy::Physics, mass))
            .friction(zero_or_more("`friction`", body.friction)?)
            .restitution(zero_or_more("`bounce`", body.bounce)?)
            // One the rules move also hits what stands still and others the rules move.
            .active_collision_types(
                ActiveCollisionTypes::default()
                    | ActiveCollisionTypes::KINEMATIC_FIXED
                    | ActiveCollisionTypes::KINEMATIC_KINEMATIC,
            )
            .active_events(ActiveEvents::COLLISION_EVENTS);
        let (handle, collider) = self.now.physics.insert(builder.pose(at), collider);
        let named = NamedBody {
            body: handle,
            collider,
            placed_a_step_ago: at,
            felt: FeltForce::of_a_body_at(Vector::ZERO),
            wheels: None,
        };
        self.now.bodies_by_name.insert(body.name.clone(), named);
        Ok(())
    }

    /// Set a body physics moves on `wheels`, `facing` a way along its own axes, its own Y up.
    /// Those ahead of their middle steer.
    pub fn put_on_wheels(
        &mut self,
        name: &str,
        facing: [f64; 3],
        wheels: &[NewWheel],
    ) -> Result<(), WorldRefusal> {
        let facing = finite_vector("the way the body faces", facing)?;
        let facing = Vector::new(facing.x, 0.0, facing.z).normalize_or_zero();
        if facing == Vector::ZERO {
            return Err(WorldRefusal::FacesNowhere);
        }
        let wheels = wheels
            .iter()
            .map(|wheel| {
                Ok((
                    finite_vector("where a wheel is", wheel.middle)?,
                    more_than_zero("a wheel's radius", wheel.radius)?,
                ))
            })
            .collect::<Result<Vec<_>, WorldRefusal>>()?;
        if wheels.is_empty() {
            return Err(WorldRefusal::NoWheels(name.to_owned()));
        }
        let gravity = self.now.physics.gravity.length();
        let body = self.body_moved_by_physics(name)?;
        // A wheel's spring pushes at every step, which a body at rest would not take up.
        *body.activation_mut() = RigidBodyActivation::cannot_sleep();
        let handle = self.named(name)?.body;
        let collider = self.collider_mut(name)?;
        let wheels = Wheels::of(handle, facing, &wheels, gravity, collider.friction());
        let weight = wheels.weight_of(collider.shape(), collider.mass());
        collider.set_mass_properties(weight);
        collider.set_friction(collider.friction() * FRAME_RUB_PER_FRICTION);
        collider.set_friction_combine_rule(CoefficientCombineRule::Min);
        self.named_mut(name)?.wheels = Some(wheels);
        Ok(())
    }

    /// Push a body on wheels on by `force` and hold it back by `brake`, its front wheels turned
    /// `steer` radians to the right, until it is told again.
    pub fn drive(
        &mut self,
        name: &str,
        force: f64,
        steer: f64,
        brake: f64,
    ) -> Result<(), WorldRefusal> {
        let force = finite("the driving force", force)?;
        let steer = finite("the steering", steer)?;
        let brake = zero_or_more("the brake", brake)?;
        let wheels = self.named_mut(name)?.wheels.as_mut();
        wheels
            .ok_or_else(|| WorldRefusal::NoWheels(name.to_owned()))?
            .drive(force, steer, brake);
        Ok(())
    }

    /// How each wheel of a body stands `fraction` of the way from a step ago to now, in the order
    /// they were put on.
    pub fn wheels_between_steps(
        &self,
        name: &str,
        fraction: f64,
    ) -> Result<Vec<WheelOnItsBody>, WorldRefusal> {
        let fraction = fraction.clamp(0.0, 1.0) as Real;
        let wheels = self.named(name)?.wheels.as_ref();
        Ok(wheels.map_or_else(Vec::new, |wheels| wheels.between_steps(fraction)))
    }

    /// The force a body physics moves feels, in g: 1 at rest on the ground, 0 as it falls. One
    /// physics does not move feels none.
    pub fn felt_g(&self, name: &str) -> Result<f64, WorldRefusal> {
        let step = self.now.physics.integration_parameters.dt;
        Ok(self.named(name)?.felt.in_g(step))
    }

    /// Give a body another weight, grip and bounce as it goes on.
    pub fn retune(
        &mut self,
        name: &str,
        mass: f64,
        friction: f64,
        bounce: f64,
    ) -> Result<(), WorldRefusal> {
        let mass = more_than_zero("`mass`", mass)?;
        let friction = zero_or_more("`friction`", friction)?;
        let bounce = zero_or_more("`bounce`", bounce)?;
        let moved_by_physics = self.body(name)?.is_dynamic();
        let handle = self.named(name)?.collider;
        let now = &mut self.now;
        let (Some(named), Some(collider)) = (
            now.bodies_by_name.get_mut(name),
            now.physics.colliders.get_mut(handle),
        ) else {
            return Err(WorldRefusal::NoSuchBody(name.to_owned()));
        };
        match &mut named.wheels {
            Some(wheels) => {
                wheels.grip_as(friction);
                let weight = wheels.weight_of(collider.shape(), mass);
                collider.set_mass_properties(weight);
                collider.set_friction(friction * FRAME_RUB_PER_FRICTION);
            }
            None => {
                collider.set_mass(mass_as_moved(moved_by_physics, mass));
                collider.set_friction(friction);
            }
        }
        collider.set_restitution(bounce);
        Ok(())
    }

    /// Move and collide every body by one step.
    pub fn step(&mut self) {
        let now = &mut self.now;
        let started = PairsThatStartedToTouch::default();
        // A wheel finds the ground among what the last step left where, and there is none yet.
        let before_the_first_step =
            (now.steps_taken == 0).then(|| places_of_the_colliders(&now.physics));
        for named in now.bodies_by_name.values_mut() {
            if let Some(body) = now.physics.bodies.get(named.body) {
                named.placed_a_step_ago = *body.position();
            }
            if let Some(wheels) = &mut named.wheels {
                wheels.push_the_body(&mut now.physics, before_the_first_step.as_ref());
            }
        }
        now.physics.step_with_events(&(), &started);
        for named in now.bodies_by_name.values_mut() {
            if let Some(body) = now
                .physics
                .bodies
                .get(named.body)
                .filter(|body| body.is_dynamic())
            {
                let step = now.physics.integration_parameters.dt;
                named.felt.take_up(body.linvel(), now.physics.gravity, step);
            }
        }
        now.steps_taken += 1;
        now.touching_without_a_push
            .extend(started.0.into_inner().unwrap_or_default());
        self.take_up_the_hits();
    }

    /// Each pair touching for the first time is a hit once it pushes: Rapier finds a pair a
    /// little before its bodies meet. Where physics moves neither they only touch.
    fn take_up_the_hits(&mut self) {
        let now = &mut self.now;
        now.hits_of_the_last_step.clear();
        if now.touching_without_a_push.is_empty() {
            return;
        }
        let physics = &now.physics;
        let name_of_each_body: HashMap<RigidBodyHandle, &String> = now
            .bodies_by_name
            .iter()
            .map(|(name, named)| (named.body, name))
            .collect();
        let body_of = |collider: ColliderHandle| physics.colliders.get(collider)?.parent();
        let name_of = |collider| name_of_each_body.get(&body_of(collider)?).copied();
        let moved_by_physics = |collider| {
            body_of(collider)
                .and_then(|body| physics.bodies.get(body))
                .is_some_and(RigidBody::is_dynamic)
        };
        let mut hits = Vec::new();
        now.touching_without_a_push.retain(|&(first, second)| {
            let Some(pair) = physics.contact_pair(first, second) else {
                return false;
            };
            if !pair.has_any_active_contact() {
                return false;
            }
            let impulse = f64::from(pair.total_impulse_magnitude());
            if impulse <= 0.0 && (moved_by_physics(first) || moved_by_physics(second)) {
                return true;
            }
            if let (Some(one), Some(other)) = (name_of(first), name_of(second)) {
                let (first, second) = if one <= other {
                    (one, other)
                } else {
                    (other, one)
                };
                hits.push(Hit {
                    first: first.clone(),
                    second: second.clone(),
                    impulse,
                });
            }
            false
        });
        hits.sort_by(|one, other| (&one.first, &one.second).cmp(&(&other.first, &other.second)));
        now.hits_of_the_last_step = hits;
    }

    /// The pairs that came to touch in the last step, in the order of their names.
    pub fn hits(&self) -> &[Hit] {
        &self.now.hits_of_the_last_step
    }

    pub fn steps_taken(&self) -> u64 {
        self.now.steps_taken
    }

    pub fn placed_at(&self, name: &str) -> Result<PlacedAt, WorldRefusal> {
        Ok(placed_at_of(self.body(name)?.position()))
    }

    /// Where each body but those nothing moves is drawn `fraction` of the way from a step ago to
    /// now, by name.
    pub fn placed_between_steps(&self, fraction: f64) -> Vec<(String, PlacedAt)> {
        let fraction = fraction.clamp(0.0, 1.0) as Real;
        self.now
            .bodies_by_name
            .iter()
            .filter_map(|(name, named)| {
                let body = self.now.physics.bodies.get(named.body)?;
                if body.is_fixed() {
                    return None;
                }
                let now = body.position();
                let before = &named.placed_a_step_ago;
                let between = Pose::from_parts(
                    before.translation.lerp(now.translation, fraction),
                    before.rotation.slerp(now.rotation, fraction),
                );
                Some((name.clone(), placed_at_of(&between)))
            })
            .collect()
    }

    /// How much of the way `from` one point `to` another a ball of this `radius` goes before it meets
    /// a body nothing moves, 1 for all of it.
    pub fn clear_way(
        &self,
        from: [f64; 3],
        to: [f64; 3],
        radius: f64,
    ) -> Result<f64, WorldRefusal> {
        let from = finite_vector("where the way starts", from)?;
        let to = finite_vector("where the way ends", to)?;
        let ball = Ball::new(more_than_zero("the ball's radius", radius)?);
        let physics = &self.now.physics;
        let before_the_first_step =
            (self.now.steps_taken == 0).then(|| places_of_the_colliders(physics));
        let places = before_the_first_step
            .as_ref()
            .unwrap_or(&physics.broad_phase)
            .as_query_pipeline(
                physics.narrow_phase.query_dispatcher(),
                &physics.bodies,
                &physics.colliders,
                QueryFilter::only_fixed(),
            );
        let met = places.cast_shape(
            &Pose::from_translation(from),
            to - from,
            &ball,
            ShapeCastOptions {
                max_time_of_impact: 1.0,
                // What the ball touches as it starts stops it only where it heads into it.
                stop_at_penetration: false,
                ..Default::default()
            },
        );
        Ok(met.map_or(1.0, |(_, met)| f64::from(met.time_of_impact)))
    }

    /// Put a body at `at` at once. One the rules move is carried there over the next step
    /// instead, pushing what is in its way.
    pub fn place(&mut self, name: &str, at: &PlacedAt) -> Result<(), WorldRefusal> {
        let at = pose_of(at)?;
        let body = self.body_mut(name)?;
        if body.body_type() == RigidBodyType::KinematicPositionBased {
            body.set_next_kinematic_position(at);
            return Ok(());
        }
        body.set_position(at, true);
        if let Some(named) = self.now.bodies_by_name.get_mut(name) {
            named.placed_a_step_ago = at;
        }
        Ok(())
    }

    /// How fast a body moves, a second.
    pub fn velocity(&self, name: &str) -> Result<[f64; 3], WorldRefusal> {
        Ok(numbers_of(self.body(name)?.linvel()))
    }

    pub fn set_velocity(&mut self, name: &str, velocity: [f64; 3]) -> Result<(), WorldRefusal> {
        let velocity = finite_vector("the velocity", velocity)?;
        let body = self.body_moved_by_physics(name)?;
        let change = velocity - body.linvel();
        body.set_linvel(velocity, true);
        self.named_mut(name)?.felt.given_a_change(change);
        Ok(())
    }

    /// How fast a body turns about each axis, in radians a second.
    pub fn spin(&self, name: &str) -> Result<[f64; 3], WorldRefusal> {
        Ok(numbers_of(self.body(name)?.angvel()))
    }

    pub fn set_spin(&mut self, name: &str, spin: [f64; 3]) -> Result<(), WorldRefusal> {
        let spin = finite_vector("the spin", spin)?;
        self.body_moved_by_physics(name)?.set_angvel(spin, true);
        Ok(())
    }

    /// Change a body's speed at once by `impulse` over its mass, pushed at the point `at` in the
    /// world, or at its middle, which does not turn it.
    pub fn push(
        &mut self,
        name: &str,
        impulse: [f64; 3],
        at: Option<[f64; 3]>,
    ) -> Result<(), WorldRefusal> {
        let impulse = finite_vector("the push", impulse)?;
        let at = at
            .map(|at| finite_vector("where the push is", at))
            .transpose()?;
        let body = self.body_moved_by_physics(name)?;
        match at {
            Some(at) => body.apply_impulse_at_point(impulse, at, true),
            None => body.apply_impulse(impulse, true),
        }
        Ok(())
    }

    /// The whole world as it is now, which [`Self::restore`] goes on from exactly.
    pub fn save(&self) -> Result<Vec<u8>, WorldRefusal> {
        postcard::to_stdvec(&self.now)
            .map_err(|failure| WorldRefusal::NotSaved(failure.to_string()))
    }

    /// Go back to a saved world, pulled by the gravity there is now, and keep the world there is
    /// where `saved` does not read.
    pub fn restore(&mut self, saved: &[u8]) -> Result<(), WorldRefusal> {
        let gravity = self.now.physics.gravity;
        self.now = postcard::from_bytes(saved)
            .map_err(|failure| WorldRefusal::SaveDoesNotRead(failure.to_string()))?;
        if self.now.physics.gravity != gravity {
            self.set_gravity(numbers_of(gravity))?;
        }
        Ok(())
    }

    fn named(&self, name: &str) -> Result<&NamedBody, WorldRefusal> {
        self.now
            .bodies_by_name
            .get(name)
            .ok_or_else(|| WorldRefusal::NoSuchBody(name.to_owned()))
    }

    fn named_mut(&mut self, name: &str) -> Result<&mut NamedBody, WorldRefusal> {
        self.now
            .bodies_by_name
            .get_mut(name)
            .ok_or_else(|| WorldRefusal::NoSuchBody(name.to_owned()))
    }

    fn collider_mut(&mut self, name: &str) -> Result<&mut Collider, WorldRefusal> {
        let handle = self.named(name)?.collider;
        self.now
            .physics
            .colliders
            .get_mut(handle)
            .ok_or_else(|| WorldRefusal::NoSuchBody(name.to_owned()))
    }

    fn body(&self, name: &str) -> Result<&RigidBody, WorldRefusal> {
        let handle = self.named(name)?.body;
        self.now
            .physics
            .bodies
            .get(handle)
            .ok_or_else(|| WorldRefusal::NoSuchBody(name.to_owned()))
    }

    fn body_mut(&mut self, name: &str) -> Result<&mut RigidBody, WorldRefusal> {
        let handle = self.named(name)?.body;
        self.now
            .physics
            .bodies
            .get_mut(handle)
            .ok_or_else(|| WorldRefusal::NoSuchBody(name.to_owned()))
    }

    fn body_moved_by_physics(&mut self, name: &str) -> Result<&mut RigidBody, WorldRefusal> {
        let body = self.body_mut(name)?;
        if body.is_dynamic() {
            Ok(body)
        } else {
            Err(WorldRefusal::NotMovedByPhysics(name.to_owned()))
        }
    }
}

/// Where every collider is, for a world that has taken no step.
fn places_of_the_colliders(physics: &PhysicsWorld) -> BroadPhaseBvh {
    let mut places = BroadPhaseBvh::new();
    for (handle, collider) in physics.colliders.iter() {
        places.set_aabb(
            &physics.integration_parameters,
            handle,
            collider.compute_aabb(),
        );
    }
    places
}

/// What Rapier is told a body weighs: 0, which it takes as a weight nothing moves, for one physics
/// does not move, as a wheel braking on it takes up the weight it is told.
fn mass_as_moved(by_physics: bool, mass: Real) -> Real {
    if by_physics { mass } else { 0.0 }
}

fn collider_of(shape: &BodyShape) -> Result<ColliderBuilder, WorldRefusal> {
    Ok(match shape {
        BodyShape::Box(sides) => {
            let [x, y, z] = sides.map(|side| more_than_zero("the box's size", side));
            ColliderBuilder::cuboid(x? / 2.0, y? / 2.0, z? / 2.0)
        }
        BodyShape::Sphere { radius } => {
            ColliderBuilder::ball(more_than_zero("the sphere's radius", *radius)?)
        }
        BodyShape::Capsule { radius, height } => {
            let radius = more_than_zero("the capsule's radius", *radius)?;
            let height = more_than_zero("the capsule's height", *height)?;
            ColliderBuilder::capsule_y((height / 2.0 - radius).max(0.0), radius)
        }
        BodyShape::Triangles(triangles) => {
            let corners: Vec<Vector> = triangles
                .iter()
                .flatten()
                .map(|corner| Vector::from_array(*corner))
                .collect();
            if !corners.iter().all(|corner| corner.is_finite()) {
                return Err(WorldRefusal::NotFinite("a corner of a triangle"));
            }
            let each: Vec<[u32; 3]> = (0..triangles.len() as u32)
                .map(|index| [3 * index, 3 * index + 1, 3 * index + 2])
                .collect();
            // A body slides from a triangle to the next without catching on the edge between, and
            // hits either side of one.
            let flags = TriMeshFlags::FIX_INTERNAL_EDGES_TWO_SIDED
                | TriMeshFlags::DELETE_DEGENERATE_TRIANGLES;
            ColliderBuilder::trimesh_with_flags(corners, each, flags)
                .map_err(|_| WorldRefusal::NoTriangles)?
        }
    })
}

fn pose_of(at: &PlacedAt) -> Result<Pose, WorldRefusal> {
    let [x, y, z, w] = at.turn.map(|number| number as Real);
    let turn = Rotation::from_xyzw(x, y, z, w);
    let length = turn.length();
    if !length.is_finite() {
        return Err(WorldRefusal::NotFinite("the turn"));
    }
    if length <= 0.0 {
        return Err(WorldRefusal::NotMoreThanZero("the turn's length"));
    }
    Ok(Pose::from_parts(
        finite_vector("the position", at.position)?,
        turn.normalize(),
    ))
}

fn placed_at_of(pose: &Pose) -> PlacedAt {
    PlacedAt {
        position: numbers_of(pose.translation),
        turn: pose.rotation.to_array().map(f64::from),
    }
}

fn numbers_of(vector: Vector) -> [f64; 3] {
    vector.to_array().map(f64::from)
}

fn finite_vector(what: &'static str, numbers: [f64; 3]) -> Result<Vector, WorldRefusal> {
    let vector = Vector::from_array(numbers.map(|number| number as Real));
    if vector.is_finite() {
        Ok(vector)
    } else {
        Err(WorldRefusal::NotFinite(what))
    }
}

fn finite(what: &'static str, number: f64) -> Result<Real, WorldRefusal> {
    let number = number as Real;
    if number.is_finite() {
        Ok(number)
    } else {
        Err(WorldRefusal::NotFinite(what))
    }
}

fn more_than_zero(what: &'static str, number: f64) -> Result<Real, WorldRefusal> {
    match finite(what, number)? {
        number if number > 0.0 => Ok(number),
        _ => Err(WorldRefusal::NotMoreThanZero(what)),
    }
}

fn zero_or_more(what: &'static str, number: f64) -> Result<Real, WorldRefusal> {
    match finite(what, number)? {
        number if number >= 0.0 => Ok(number),
        _ => Err(WorldRefusal::BelowZero(what)),
    }
}
