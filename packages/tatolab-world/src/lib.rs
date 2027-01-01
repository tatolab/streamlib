// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! `tatolab.world._world_native`: a world's bodies, in Rust, for the World node.

pub mod rigid_bodies;

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyBytes;

use crate::rigid_bodies::{BodyShape, MovedBy, NewBody, PlacedAt, RigidBodies, WorldRefusal};

impl From<WorldRefusal> for PyErr {
    fn from(refusal: WorldRefusal) -> Self {
        PyValueError::new_err(refusal.to_string())
    }
}

type Position = [f64; 3];
type Turn = [f64; 4];

/// The bodies of one world, moved and collided a whole step at a time.
#[pyclass(
    name = "RigidBodies",
    module = "tatolab.world._world_native",
    unsendable
)]
struct PyRigidBodies {
    bodies: RigidBodies,
}

#[pymethods]
impl PyRigidBodies {
    /// A world with no bodies, taking `steps_per_second` steps for each second of its own time.
    #[new]
    fn new(steps_per_second: u32, gravity: Position) -> PyResult<Self> {
        Ok(Self {
            bodies: RigidBodies::new(steps_per_second, gravity)?,
        })
    }

    /// Add a body moved by `nothing`, `physics` or `rules`, colliding as a `box`, a `sphere` or a
    /// `capsule` that fills `size`, its middle at `position`, turned by a quaternion's x, y, z, w.
    #[expect(
        clippy::too_many_arguments,
        reason = "each is one thing a body is, and Python names them"
    )]
    #[pyo3(signature = (name, moved_by, shape, size, position, turn, *, mass, friction, bounce))]
    fn add(
        &mut self,
        name: String,
        moved_by: &str,
        shape: &str,
        size: Position,
        position: Position,
        turn: Turn,
        mass: f64,
        friction: f64,
        bounce: f64,
    ) -> PyResult<()> {
        Ok(self.bodies.add(&NewBody {
            name,
            moved_by: moved_by_named(moved_by)?,
            shape: shape_named(shape, size)?,
            at: PlacedAt { position, turn },
            mass,
            friction,
            bounce,
        })?)
    }

    /// Pull the bodies by another gravity from the next step on.
    fn set_gravity(&mut self, gravity: Position) -> PyResult<()> {
        Ok(self.bodies.set_gravity(gravity)?)
    }

    /// Give a body another weight, grip and bounce as it goes on.
    #[pyo3(signature = (name, *, mass, friction, bounce))]
    fn retune(&mut self, name: &str, mass: f64, friction: f64, bounce: f64) -> PyResult<()> {
        Ok(self.bodies.retune(name, mass, friction, bounce)?)
    }

    /// Move and collide every body by one step.
    fn step(&mut self) {
        self.bodies.step();
    }

    /// How many steps the world has taken.
    #[getter]
    fn steps_taken(&self) -> u64 {
        self.bodies.steps_taken()
    }

    /// Each pair that came to touch in the last step, as `(name, name, impulse)`.
    fn hits(&self) -> Vec<(String, String, f64)> {
        self.bodies
            .hits()
            .iter()
            .map(|hit| (hit.first.clone(), hit.second.clone(), hit.impulse))
            .collect()
    }

    /// Where a body's middle is and how it is turned.
    fn placed_at(&self, name: &str) -> PyResult<(Position, Turn)> {
        let at = self.bodies.placed_at(name)?;
        Ok((at.position, at.turn))
    }

    /// Where every body is drawn `fraction` of the way from a step ago to now, as
    /// `(name, position, turn)`.
    fn placed_between_steps(&self, fraction: f64) -> Vec<(String, Position, Turn)> {
        self.bodies
            .placed_between_steps(fraction)
            .into_iter()
            .map(|(name, at)| (name, at.position, at.turn))
            .collect()
    }

    /// Put a body somewhere at once; one the rules move is carried there over the next step.
    fn place(&mut self, name: &str, position: Position, turn: Turn) -> PyResult<()> {
        Ok(self.bodies.place(name, &PlacedAt { position, turn })?)
    }

    fn velocity(&self, name: &str) -> PyResult<Position> {
        Ok(self.bodies.velocity(name)?)
    }

    fn set_velocity(&mut self, name: &str, velocity: Position) -> PyResult<()> {
        Ok(self.bodies.set_velocity(name, velocity)?)
    }

    /// How fast a body turns about each axis, in radians a second.
    fn spin(&self, name: &str) -> PyResult<Position> {
        Ok(self.bodies.spin(name)?)
    }

    fn set_spin(&mut self, name: &str, spin: Position) -> PyResult<()> {
        Ok(self.bodies.set_spin(name, spin)?)
    }

    /// Change a body's speed at once by `impulse` over its mass, at a point of the world or at
    /// its middle.
    #[pyo3(signature = (name, impulse, at=None))]
    fn push(&mut self, name: &str, impulse: Position, at: Option<Position>) -> PyResult<()> {
        Ok(self.bodies.push(name, impulse, at)?)
    }

    /// The whole world as it is now, which `restore` goes on from exactly.
    fn save<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyBytes>> {
        Ok(PyBytes::new(py, &self.bodies.save()?))
    }

    /// Go back to a saved world, pulled by the gravity there is now. Raises `ValueError` for one that does not read, keeping the
    /// world there is.
    fn restore(&mut self, saved: &[u8]) -> PyResult<()> {
        Ok(self.bodies.restore(saved)?)
    }
}

fn moved_by_named(name: &str) -> PyResult<MovedBy> {
    match name {
        "nothing" => Ok(MovedBy::Nothing),
        "physics" => Ok(MovedBy::Physics),
        "rules" => Ok(MovedBy::Rules),
        other => Err(PyValueError::new_err(format!(
            "a body is moved by nothing, physics or rules, not {other:?}"
        ))),
    }
}

/// The shape `name` names, as large as fits in a box of `size`.
fn shape_named(name: &str, size: Position) -> PyResult<BodyShape> {
    let [x, y, z] = size;
    match name {
        "box" => Ok(BodyShape::Box(size)),
        "sphere" => Ok(BodyShape::Sphere {
            radius: x.max(y).max(z) / 2.0,
        }),
        "capsule" => Ok(BodyShape::Capsule {
            radius: x.max(z) / 2.0,
            height: y,
        }),
        other => Err(PyValueError::new_err(format!(
            "a body's shape is box, sphere or capsule, not {other:?}"
        ))),
    }
}

#[pymodule]
fn _world_native(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<PyRigidBodies>()
}
