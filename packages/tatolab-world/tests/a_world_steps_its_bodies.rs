// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A world moves and collides its bodies a whole step at a time, says what hit what, and goes on
//! from a save exactly.

use _world_native::rigid_bodies::{
    BodyShape, Hit, MovedBy, NewBody, PlacedAt, RigidBodies, WorldRefusal,
};

const STEPS_PER_SECOND: u32 = 120;
const UPRIGHT: [f64; 4] = [0.0, 0.0, 0.0, 1.0];

fn body(name: &str, moved_by: MovedBy, shape: BodyShape, position: [f64; 3]) -> NewBody {
    NewBody {
        name: name.to_owned(),
        moved_by,
        shape,
        at: PlacedAt {
            position,
            turn: UPRIGHT,
        },
        mass: 2.0,
        friction: 0.5,
        bounce: 0.0,
    }
}

/// A floor whose top is at 0.
fn a_world_with_a_floor() -> RigidBodies {
    let mut world = RigidBodies::new(STEPS_PER_SECOND, [0.0, -9.81, 0.0]).unwrap();
    world
        .add(&body(
            "floor",
            MovedBy::Nothing,
            BodyShape::Box([100.0, 1.0, 100.0]),
            [0.0, -0.5, 0.0],
        ))
        .unwrap();
    world
}

fn a_crate(name: &str, position: [f64; 3]) -> NewBody {
    body(name, MovedBy::Physics, BodyShape::Box([1.0; 3]), position)
}

fn a_leaning_pile() -> RigidBodies {
    let mut world = a_world_with_a_floor();
    for index in 0..40 {
        let high = f64::from(index);
        world
            .add(&a_crate(
                &format!("crate{index}"),
                [0.13 * high, 0.6 + 1.05 * high, 0.07 * high],
            ))
            .unwrap();
    }
    world
}

#[test]
fn a_dropped_crate_hits_the_floor_once_as_hard_as_it_fell_and_comes_to_rest_on_it() {
    let mut world = a_world_with_a_floor();
    world.add(&a_crate("crate", [0.0, 3.0, 0.0])).unwrap();
    let mut hits = Vec::new();
    for _ in 0..3 * STEPS_PER_SECOND {
        world.step();
        hits.extend(world.hits().to_vec());
    }

    let [hit] = hits.as_slice() else {
        panic!("one hit: {hits:?}");
    };
    assert_eq!(
        (hit.first.as_str(), hit.second.as_str()),
        ("crate", "floor")
    );
    let speed_after_falling = (2.0_f64 * 9.81 * 2.5).sqrt();
    let change_of_speed = hit.impulse / 2.0;
    assert!(
        (change_of_speed / speed_after_falling - 1.0).abs() < 0.1,
        "{change_of_speed} against {speed_after_falling}"
    );
    let at = world.placed_at("crate").unwrap();
    assert!((at.position[1] - 0.5).abs() < 0.01, "{at:?}");
}

#[test]
fn a_world_goes_on_from_a_save_bit_for_bit() {
    let mut world = a_leaning_pile();
    for _ in 0..150 {
        world.step();
    }
    let saved = world.save().unwrap();
    let mut another = a_world_with_a_floor();
    another.restore(&saved).unwrap();
    assert_eq!(world.hits(), another.hits());

    for _ in 0..300 {
        world.push("crate3", [0.4, 0.0, 0.1], None).unwrap();
        another.push("crate3", [0.4, 0.0, 0.1], None).unwrap();
        world.step();
        another.step();
        assert_eq!(world.hits(), another.hits());
    }

    assert_eq!(another.steps_taken(), 450);
    assert_eq!(
        world.placed_between_steps(0.5),
        another.placed_between_steps(0.5)
    );
    assert_eq!(world.save().unwrap(), another.save().unwrap());
}

#[test]
fn a_body_is_drawn_between_its_last_two_steps_and_not_dragged_when_it_is_placed() {
    let mut world = RigidBodies::new(10, [0.0; 3]).unwrap();
    world.add(&a_crate("crate", [0.0; 3])).unwrap();
    world.set_velocity("crate", [10.0, 0.0, 0.0]).unwrap();
    world.step();
    world.step();

    let across =
        |world: &RigidBodies, fraction| world.placed_between_steps(fraction)[0].1.position[0];
    assert!((across(&world, 0.0) - 1.0).abs() < 1e-5);
    assert!((across(&world, 0.25) - 1.25).abs() < 1e-5);
    assert!((across(&world, 1.0) - 2.0).abs() < 1e-5);

    let far = PlacedAt {
        position: [50.0, 0.0, 0.0],
        turn: UPRIGHT,
    };
    world.place("crate", &far).unwrap();
    assert!((across(&world, 0.25) - 50.0).abs() < 1e-5);
}

#[test]
fn a_body_the_rules_move_pushes_others_and_is_pushed_by_none() {
    let mut world = RigidBodies::new(STEPS_PER_SECOND, [0.0; 3]).unwrap();
    world
        .add(&body(
            "lift",
            MovedBy::Rules,
            BodyShape::Box([4.0, 0.2, 4.0]),
            [0.0; 3],
        ))
        .unwrap();
    world.add(&a_crate("crate", [0.0, 0.61, 0.0])).unwrap();
    for step in 1..=STEPS_PER_SECOND {
        let height = f64::from(step) / f64::from(STEPS_PER_SECOND);
        let at = PlacedAt {
            position: [0.0, height, 0.0],
            turn: UPRIGHT,
        };
        world.place("lift", &at).unwrap();
        world.step();
    }
    assert!((world.placed_at("lift").unwrap().position[1] - 1.0).abs() < 1e-5);
    assert!(world.placed_at("crate").unwrap().position[1] > 1.5);
}

#[test]
fn a_body_that_cannot_be_is_refused_and_a_save_that_does_not_read_changes_nothing() {
    let mut world = a_world_with_a_floor();
    assert_eq!(
        world.add(&a_crate("floor", [0.0; 3])),
        Err(WorldRefusal::BodyNamedTwice("floor".to_owned()))
    );
    assert_eq!(
        world.add(&a_crate("lost", [f64::NAN, 0.0, 0.0])),
        Err(WorldRefusal::NotFinite("the position"))
    );
    let flat = body(
        "flat",
        MovedBy::Physics,
        BodyShape::Box([1.0, 0.0, 1.0]),
        [0.0; 3],
    );
    assert_eq!(
        world.add(&flat),
        Err(WorldRefusal::NotMoreThanZero("the box's size"))
    );
    assert_eq!(
        world.velocity("lost"),
        Err(WorldRefusal::NoSuchBody("lost".to_owned()))
    );
    assert!(matches!(
        world.restore(b"not a world"),
        Err(WorldRefusal::SaveDoesNotRead(_))
    ));
    assert!(world.placed_at("floor").is_ok());
}

#[test]
fn a_crate_at_rest_rises_once_gravity_is_turned_over() {
    let mut world = a_world_with_a_floor();
    world.add(&a_crate("crate", [0.0, 0.5, 0.0])).unwrap();
    for _ in 0..5 * STEPS_PER_SECOND {
        world.step();
    }
    world.set_gravity([0.0, 1.0, 0.0]).unwrap();
    for _ in 0..STEPS_PER_SECOND {
        world.step();
    }
    let height = world.placed_at("crate").unwrap().position[1];
    assert!((height - 1.0).abs() < 0.05, "{height}");
}

#[test]
fn a_restored_world_is_pulled_by_the_gravity_there_is_now() {
    let mut world = a_world_with_a_floor();
    world.add(&a_crate("crate", [0.0, 3.0, 0.0])).unwrap();
    let saved = world.save().unwrap();
    world.set_gravity([0.0; 3]).unwrap();
    world.restore(&saved).unwrap();
    for _ in 0..STEPS_PER_SECOND {
        world.step();
    }
    assert_eq!(world.placed_at("crate").unwrap().position[1], 3.0);
}

#[test]
fn a_body_the_rules_move_hits_a_wall_without_a_push_and_has_no_speed_to_change() {
    let mut world = RigidBodies::new(STEPS_PER_SECOND, [0.0; 3]).unwrap();
    let side = BodyShape::Box([1.0; 3]);
    world
        .add(&body("paddle", MovedBy::Rules, side.clone(), [0.0; 3]))
        .unwrap();
    world
        .add(&body("wall", MovedBy::Nothing, side, [3.0, 0.0, 0.0]))
        .unwrap();
    let mut hits = Vec::new();
    for step in 1..=STEPS_PER_SECOND {
        let at = PlacedAt {
            position: [
                2.5 * f64::from(step) / f64::from(STEPS_PER_SECOND),
                0.0,
                0.0,
            ],
            turn: UPRIGHT,
        };
        world.place("paddle", &at).unwrap();
        world.step();
        hits.extend(world.hits().to_vec());
    }
    assert_eq!(
        hits,
        [Hit {
            first: "paddle".to_owned(),
            second: "wall".to_owned(),
            impulse: 0.0
        }]
    );
    for refused in [
        world.set_velocity("paddle", [1.0; 3]),
        world.set_spin("paddle", [1.0; 3]),
        world.push("wall", [1.0; 3], None),
    ] {
        assert!(matches!(refused, Err(WorldRefusal::NotMovedByPhysics(_))));
    }
}

#[test]
fn a_body_given_another_mass_takes_it_up_as_it_goes_on() {
    let mut world = RigidBodies::new(STEPS_PER_SECOND, [0.0; 3]).unwrap();
    world.add(&a_crate("crate", [0.0; 3])).unwrap();
    world.step();
    world.retune("crate", 4.0, 0.5, 0.0).unwrap();
    world.step();
    world.push("crate", [8.0, 0.0, 0.0], None).unwrap();
    assert!((world.velocity("crate").unwrap()[0] - 2.0).abs() < 1e-5);
}

/// Flat ground at 0 of two triangles for each of 40 by 40 squares, all of them facing down.
fn ground_of_triangles() -> BodyShape {
    let mut triangles = Vec::new();
    for column in -20..20_i16 {
        for row in -20..20_i16 {
            let (x, z) = (f32::from(column) * 0.37, f32::from(row) * 0.37);
            let (x1, z1) = (x + 0.37, z + 0.37);
            triangles.push([[x, 0.0, z], [x1, 0.0, z], [x, 0.0, z1]]);
            triangles.push([[x1, 0.0, z], [x1, 0.0, z1], [x, 0.0, z1]]);
        }
    }
    BodyShape::Triangles(triangles)
}

#[test]
fn a_body_slides_over_ground_of_triangles_without_catching_on_an_edge() {
    let mut world = RigidBodies::new(STEPS_PER_SECOND, [0.0, -9.81, 0.0]).unwrap();
    let mut ground = body("ground", MovedBy::Nothing, ground_of_triangles(), [0.0; 3]);
    let mut sled = a_crate("sled", [-5.0, 0.5, 0.1]);
    (ground.friction, sled.friction) = (0.0, 0.0);
    world.add(&ground).unwrap();
    world.add(&sled).unwrap();
    world.set_velocity("sled", [4.0, 0.0, 0.3]).unwrap();
    for _ in 0..2 * STEPS_PER_SECOND {
        world.step();
        let [_, height, _] = world.placed_at("sled").unwrap().position;
        assert!((height - 0.5).abs() < 0.01, "it is thrown to {height}");
    }
    let [along, _, _] = world.velocity("sled").unwrap();
    assert!((along - 4.0).abs() < 0.05, "it is slowed to {along}");
}

#[test]
fn physics_moves_no_triangles_and_none_are_no_body() {
    let mut world = a_world_with_a_floor();
    let moved = body("sheet", MovedBy::Physics, ground_of_triangles(), [0.0; 3]);
    assert_eq!(
        world.add(&moved),
        Err(WorldRefusal::MeshMovedByPhysics("sheet".to_owned()))
    );
    let empty = body(
        "empty",
        MovedBy::Nothing,
        BodyShape::Triangles(Vec::new()),
        [0.0; 3],
    );
    assert_eq!(world.add(&empty), Err(WorldRefusal::NoTriangles));
}
