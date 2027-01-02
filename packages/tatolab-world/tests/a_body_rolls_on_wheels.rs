// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A body on wheels stands on its springs, is driven, steered and braked, and says the force it
//! feels.

use _world_native::rigid_bodies::{
    BodyShape, MovedBy, NewBody, PlacedAt, RigidBodies, WorldRefusal,
};
use _world_native::wheels::NewWheel;

const UPRIGHT: [f64; 4] = [0.0, 0.0, 0.0, 1.0];
const WHEEL: f64 = 0.35;
/// How high the car's middle stands.
const HEIGHT: f64 = 0.7;
const A_SECOND: u32 = 120;

fn body(name: &str, moved_by: MovedBy, size: [f64; 3], position: [f64; 3], mass: f64) -> NewBody {
    NewBody {
        name: name.to_owned(),
        moved_by,
        shape: BodyShape::Box(size),
        at: PlacedAt {
            position,
            turn: UPRIGHT,
        },
        mass,
        friction: 0.5,
        bounce: 0.0,
    }
}

/// A car facing -Z on a wide floor whose top is at 0, its front wheels first.
fn a_car() -> RigidBodies {
    let mut world = RigidBodies::new(A_SECOND, [0.0, -9.81, 0.0]).unwrap();
    let floor = [1000.0, 1.0, 1000.0];
    world
        .add(&body(
            "floor",
            MovedBy::Nothing,
            floor,
            [0.0, -0.5, 0.0],
            1.0,
        ))
        .unwrap();
    let car = body(
        "car",
        MovedBy::Physics,
        [1.8, 1.0, 4.6],
        [0.0, HEIGHT, 0.0],
        1200.0,
    );
    world.add(&car).unwrap();
    let wheels: Vec<NewWheel> = [(-1.3, -0.8), (-1.3, 0.8), (1.3, -0.8), (1.3, 0.8)]
        .map(|(z, x)| NewWheel {
            middle: [x, WHEEL - HEIGHT, z],
            radius: WHEEL,
        })
        .to_vec();
    world
        .put_on_wheels("car", [0.0, 0.0, -1.0], &wheels)
        .unwrap();
    world
}

fn run(world: &mut RigidBodies, seconds: u32) {
    for _ in 0..seconds * A_SECOND {
        world.step();
    }
}

fn position(world: &RigidBodies) -> [f64; 3] {
    world.placed_at("car").unwrap().position
}

/// How fast the car goes the way it faces.
fn speed_ahead(world: &RigidBodies) -> f64 {
    let at = world.placed_at("car").unwrap();
    let [x, y, z, w] = at.turn;
    let ahead = [
        -2.0 * (x * z + y * w),
        -2.0 * (y * z - x * w),
        -(1.0 - 2.0 * (x * x + y * y)),
    ];
    let velocity = world.velocity("car").unwrap();
    (0..3).map(|axis| ahead[axis] * velocity[axis]).sum()
}

#[test]
fn a_car_stands_where_it_is_put_with_its_wheels_on_the_ground() {
    let mut world = a_car();
    for _ in 0..3 * A_SECOND {
        world.step();
        let [x, y, z] = position(&world);
        assert!(x.abs() < 1e-3 && z.abs() < 1e-3, "it creeps to {x}, {z}");
        assert!((y - HEIGHT).abs() < 0.01, "it bobs to {y}");
    }
    for wheel in world.wheels_between_steps("car", 1.0).unwrap() {
        let bottom = position(&world)[1] + wheel.middle[1] - WHEEL;
        assert!(bottom.abs() < 0.01, "a wheel's bottom is at {bottom}");
    }
}

#[test]
fn a_force_drives_it_the_way_it_faces_and_rolls_its_wheels() {
    let mut world = a_car();
    world.drive("car", 6000.0, 0.0, 0.0).unwrap();
    for _ in 0..A_SECOND {
        world.step();
    }
    // 6000 over 1200 for a second.
    assert!(
        (speed_ahead(&world) - 5.0).abs() < 0.2,
        "{}",
        speed_ahead(&world)
    );
    assert!(position(&world)[2] < -2.0 && position(&world)[0].abs() < 0.05);

    // Rolling ahead, toward -Z, the top of a wheel goes toward -Z: a turn about -X.
    let turned_in_a_step = |index: usize| {
        let before = world.wheels_between_steps("car", 0.0).unwrap()[index].turn;
        let now = world.wheels_between_steps("car", 1.0).unwrap()[index].turn;
        2.0 * (now[0] * before[3] - now[3] * before[0])
    };
    let expected = -speed_ahead(&world) / f64::from(A_SECOND) / WHEEL;
    for index in 0..4 {
        let turned = turned_in_a_step(index);
        assert!((turned - expected).abs() < 0.01, "{turned}, not {expected}");
    }

    world.drive("car", -6000.0, 0.0, 0.0).unwrap();
    run(&mut world, 2);
    assert!(speed_ahead(&world) < -4.0, "it backs up");
}

#[test]
fn it_turns_to_the_right_by_its_front_wheels() {
    let mut world = a_car();
    world.drive("car", 3000.0, 0.3, 0.0).unwrap();
    run(&mut world, 2);
    // Facing -Z, its right is +X.
    assert!(position(&world)[0] > 0.5, "{:?}", position(&world));
    let [_, up_turn, _, _] = world.placed_at("car").unwrap().turn;
    assert!(up_turn < -0.1, "it is turned by {up_turn}");
    let wheels = world.wheels_between_steps("car", 1.0).unwrap();
    assert_eq!(wheels[2].turn[1], 0.0, "a rear wheel does not steer");
    assert!(
        wheels[0].turn[1].hypot(wheels[0].turn[2]) > 0.1,
        "a front wheel steers"
    );
}

#[test]
fn a_hard_turn_at_speed_slides_and_does_not_roll_it_over() {
    let mut world = a_car();
    world.drive("car", 9000.0, 0.0, 0.0).unwrap();
    run(&mut world, 3);
    world.drive("car", 0.0, 0.6, 0.0).unwrap();
    for _ in 0..3 * A_SECOND {
        world.step();
        let [x, _, z, _] = world.placed_at("car").unwrap().turn;
        assert!(1.0 - 2.0 * (x * x + z * z) > 0.8, "it leans over");
    }
}

#[test]
fn its_brakes_stop_it_and_hold_it() {
    let mut world = a_car();
    world.drive("car", 9000.0, 0.0, 0.0).unwrap();
    run(&mut world, 2);
    let from = speed_ahead(&world);
    assert!(from > 12.0);
    world.drive("car", 0.0, 0.0, 12000.0).unwrap();
    run(&mut world, 1);
    let after = speed_ahead(&world);
    assert!(
        (from - after - 10.0).abs() < 1.5,
        "a second of it slows {from} to {after}"
    );
    run(&mut world, 2);
    let at = position(&world);
    run(&mut world, 1);
    assert!((position(&world)[2] - at[2]).abs() < 0.01, "it rolls on");
}

#[test]
fn a_crash_is_felt_in_g() {
    let mut world = a_car();
    run(&mut world, 1);
    assert!(
        (world.felt_g("car").unwrap() - 1.0).abs() < 0.02,
        "1 g at rest"
    );

    let wall = body(
        "wall",
        MovedBy::Nothing,
        [20.0, 4.0, 1.0],
        [0.0, 2.0, -12.0],
        1.0,
    );
    world.add(&wall).unwrap();
    world.set_velocity("car", [0.0, 0.0, -10.0]).unwrap();
    world.step();
    assert!(
        world.felt_g("car").unwrap() < 1.1,
        "a speed it is given is no force"
    );
    let mut hardest = 0.0_f64;
    for _ in 0..2 * A_SECOND {
        world.step();
        hardest = hardest.max(world.felt_g("car").unwrap());
    }
    // 10 meters a second lost in a 20th of a second.
    assert!((15.0..30.0).contains(&hardest), "{hardest} g");

    world
        .place(
            "car",
            &PlacedAt {
                position: [0.0, 500.0, 50.0],
                turn: UPRIGHT,
            },
        )
        .unwrap();
    run(&mut world, 1);
    assert!(world.felt_g("car").unwrap() < 0.01, "nothing as it falls");
}

#[test]
fn a_car_goes_on_from_a_save_bit_for_bit() {
    let mut world = a_car();
    world.drive("car", 7000.0, 0.2, 0.0).unwrap();
    run(&mut world, 1);
    let saved = world.save().unwrap();
    run(&mut world, 2);
    let end = (
        world.placed_at("car").unwrap(),
        world.wheels_between_steps("car", 0.5).unwrap(),
    );
    world.restore(&saved).unwrap();
    run(&mut world, 2);
    let again = (
        world.placed_at("car").unwrap(),
        world.wheels_between_steps("car", 0.5).unwrap(),
    );
    assert_eq!(end, again);
}

#[test]
fn a_heavier_car_gains_speed_slower_and_stays_on_its_wheels() {
    let mut world = a_car();
    world.retune("car", 2400.0, 0.5, 0.0).unwrap();
    world.drive("car", 6000.0, 0.0, 0.0).unwrap();
    run(&mut world, 1);
    assert!((speed_ahead(&world) - 2.5).abs() < 0.2);
    assert!((position(&world)[1] - HEIGHT).abs() < 0.03);
}

#[test]
fn only_a_body_on_wheels_drives_and_only_one_physics_moves_goes_on_them() {
    let mut world = a_car();
    let refused = world.drive("floor", 1.0, 0.0, 0.0);
    assert_eq!(refused, Err(WorldRefusal::NoWheels("floor".to_owned())));
    let wheel = NewWheel {
        middle: [0.0; 3],
        radius: 0.3,
    };
    let refused = world.put_on_wheels("floor", [0.0, 0.0, 1.0], &[wheel]);
    assert_eq!(
        refused,
        Err(WorldRefusal::NotMovedByPhysics("floor".to_owned()))
    );
    let refused = world.put_on_wheels("car", [0.0, 1.0, 0.0], &[wheel]);
    assert_eq!(refused, Err(WorldRefusal::FacesNowhere));
}

#[test]
fn a_car_sends_a_light_body_at_rest_flying() {
    for waits in [0, 4] {
        let mut world = a_car();
        let cone = body(
            "cone",
            MovedBy::Physics,
            [0.4, 0.7, 0.4],
            [0.5, 0.35, -8.0],
            2.5,
        );
        world.add(&cone).unwrap();
        run(&mut world, waits);
        world.set_velocity("car", [0.0, 0.0, -8.0]).unwrap();
        run(&mut world, 1);
        let speed = speed_ahead(&world);
        assert!(
            speed > 7.0,
            "after {waits} s at rest it slows the car to {speed}"
        );
        assert!(world.placed_at("cone").unwrap().position[2] < -9.0);
    }
}

#[test]
fn a_brake_takes_from_the_force_that_drives_it() {
    let speed_after_a_second = |force: f64, brake: f64| {
        let mut world = a_car();
        world.drive("car", force, 0.0, brake).unwrap();
        run(&mut world, 1);
        speed_ahead(&world)
    };
    assert!((speed_after_a_second(6000.0, 3600.0) - 2.0).abs() < 0.2);
    assert!(speed_after_a_second(6000.0, 7000.0).abs() < 0.05);

    // Driven back as it rolls ahead, both slow it.
    let mut world = a_car();
    world.set_velocity("car", [0.0, 0.0, -10.0]).unwrap();
    world.drive("car", -2400.0, 0.0, 2400.0).unwrap();
    run(&mut world, 1);
    assert!((speed_ahead(&world) - 6.0).abs() < 0.3);
}

#[test]
fn a_car_stands_as_high_when_gravity_changes_and_grips_by_the_ground_it_is_on() {
    let mut world = a_car();
    for gravity in [-30.0, -1.6, -9.81] {
        world.set_gravity([0.0, gravity, 0.0]).unwrap();
        run(&mut world, 4);
        let high = position(&world)[1];
        assert!((high - HEIGHT).abs() < 0.01, "{high} at {gravity}");
    }

    let slows_by = |friction: f64| {
        let mut world = a_car();
        world.retune("floor", 1.0, friction, 0.0).unwrap();
        world.set_velocity("car", [0.0, 0.0, -20.0]).unwrap();
        world.drive("car", 0.0, 0.0, 60000.0).unwrap();
        run(&mut world, 1);
        20.0 - speed_ahead(&world)
    };
    assert!(slows_by(0.0) < 0.7 * slows_by(0.5));
}

#[test]
fn a_car_on_top_of_crates_backs_off_them() {
    let mut world = a_car();
    for (index, x) in [-0.4, 0.4].into_iter().enumerate() {
        let crate_under_it = body(
            &format!("crate{index}"),
            MovedBy::Physics,
            [0.4, 0.3, 0.4],
            [x, 0.15, 0.0],
            6.0,
        );
        world.add(&crate_under_it).unwrap();
    }
    world
        .place(
            "car",
            &PlacedAt {
                position: [0.0, 0.85, 0.0],
                turn: UPRIGHT,
            },
        )
        .unwrap();
    run(&mut world, 1);
    let hung_at = position(&world)[2];

    world.drive("car", -4000.0, 0.0, 0.0).unwrap();
    run(&mut world, 3);

    let backed_off = position(&world)[2] - hung_at;
    assert!(backed_off > 3.0, "it went {backed_off} back");
}

/// How far back the car goes in three seconds of reverse, put down at `height` and turned `turn`
/// over four crates that hold its wheels off the ground.
fn backed_off_four_crates(height: f64, turn: [f64; 4]) -> f64 {
    let mut world = a_car();
    for (index, (x, z)) in [(-0.4, -1.2), (0.4, -1.2), (-0.4, 1.2), (0.4, 1.2)]
        .into_iter()
        .enumerate()
    {
        let crate_under_it = body(
            &format!("crate{index}"),
            MovedBy::Physics,
            [0.5, 0.5, 0.5],
            [x, 0.25, z],
            6.0,
        );
        world.add(&crate_under_it).unwrap();
    }
    let position_over_them = [0.0, height, 0.0];
    world
        .place(
            "car",
            &PlacedAt {
                position: position_over_them,
                turn,
            },
        )
        .unwrap();
    run(&mut world, 1);
    let hung_at = position(&world)[2];
    world.drive("car", -4000.0, 0.0, 0.0).unwrap();
    run(&mut world, 3);
    position(&world)[2] - hung_at
}

#[test]
fn a_car_lying_on_scenery_claws_itself_off_it_however_little_its_wheels_touch() {
    // Two triangles facing up under the frame, and a box as high, from where the springs still
    // reach the ground but press on it with next to nothing to where they do not.
    for height in [0.275_f32, 0.28, 0.4] {
        let [a, b, c, d] =
            [[-0.5, -1.0], [-0.5, 1.0], [0.5, 1.0], [0.5, -1.0]].map(|[x, z]| [x, 0.0, z]);
        let tall = f64::from(height);
        for (shape, middle) in [
            (BodyShape::Triangles(vec![[a, b, c], [a, c, d]]), tall),
            (BodyShape::Box([1.0, tall, 2.0]), tall / 2.0),
        ] {
            let mut world = a_car();
            let mut slab = body("slab", MovedBy::Nothing, [1.0; 3], [0.0, middle, 0.0], 1.0);
            slab.shape = shape;
            world.add(&slab).unwrap();
            let over_it = PlacedAt {
                position: [0.0, tall + 0.51, 0.0],
                turn: UPRIGHT,
            };
            world.place("car", &over_it).unwrap();
            run(&mut world, 1);
            let hung_at = position(&world)[2];
            world.drive("car", -4000.0, 0.0, 0.0).unwrap();
            run(&mut world, 3);
            let backed_off = position(&world)[2] - hung_at;
            assert!(backed_off > 2.0, "{height} up, it went {backed_off} back");
        }
    }
}

#[test]
fn a_car_lying_on_crates_with_every_wheel_off_the_ground_claws_itself_off_them() {
    let backed_off = backed_off_four_crates(1.01, UPRIGHT);
    assert!(backed_off > 2.0, "it went {backed_off} back");

    let on_its_roof = backed_off_four_crates(1.01, [0.0, 0.0, 1.0, 0.0]);
    assert!(on_its_roof.abs() < 0.1, "it went {on_its_roof} back");
}

#[test]
fn the_way_to_a_point_is_clear_as_far_as_a_body_nothing_moves() {
    let mut world = a_car();
    let wall = body(
        "wall",
        MovedBy::Nothing,
        [10.0, 10.0, 1.0],
        [0.0, 0.0, 10.5],
        1.0,
    );
    world.add(&wall).unwrap();
    let over_the_car = [0.0, 2.0, 0.0];
    // The ball's middle stops its radius short of the wall, before the world has stepped and after.
    for _ in 0..2 {
        let clear = world
            .clear_way(over_the_car, [0.0, 2.0, 20.0], 0.5)
            .unwrap();
        assert!((clear - 0.475).abs() < 1e-3, "{clear}");
        world.step();
    }
    // A ball that starts on the floor is free to leave it, and not to go through it.
    let off_the_floor = world.clear_way([5.0, 0.1, 0.0], [5.0, 2.0, 0.0], 0.5);
    assert_eq!(off_the_floor.unwrap(), 1.0);
    let into_the_floor = world.clear_way([5.0, 0.1, 0.0], [5.0, -2.0, 0.0], 0.5);
    assert_eq!(into_the_floor.unwrap(), 0.0);
    // A car is a body physics moves, which is in no camera's way.
    let through_the_car = world.clear_way([0.0, 0.8, -5.0], [0.0, 0.8, 5.0], 0.1);
    assert_eq!(through_the_car.unwrap(), 1.0);
}
