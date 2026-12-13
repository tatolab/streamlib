// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How the builds of a scope's computed values stand, as a node's diagnostics read them: each
//! named by the type it holds and where it is declared, whether it holds a value, how its latest
//! build went, and nothing once the scope closes.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod common;

use common::Counted;
use streamlib_scope::{
    BuildFailure, BuildsOfAComputedValue, ComputedValueDeclared, DeviceRefusal, EndOfABuiltValue,
    FIRST_DOUBLING_WAIT, FrameView, LastBuild, ScopeBeingDeclared, WhyTheDeviceRefused, computed,
    computed_declared_as, the_end_of_the_value_this_build_returns,
};

/// A kernel built for a tap count, standing in for a compiled blur shader.
#[derive(Debug, PartialEq)]
struct BlurKernel {
    taps: u32,
}

const SETTLE: Duration = Duration::from_secs(5);

/// Run frames until `done` holds in one, failing once `SETTLE` runs out.
fn run_frames_until(view: &mut FrameView, mut done: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + SETTLE;
    while view.run_frame(&mut done) != Some(true) {
        assert!(std::time::Instant::now() < deadline, "no frame got there");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Mental-revert: a report read from the build's handle alone would name no computed value, and
/// one that read the view instead of the scope would show the failed first build as building.
#[test]
fn the_builds_of_each_computed_value_name_it_and_say_whether_it_holds_a_value() {
    let mut declared = ScopeBeingDeclared::new();
    let taps = declared.input(4_u32);
    let declared_on = line!() + 2;
    let kernel = declared.declare(|| {
        computed(move || {
            let taps = *taps.get();
            if taps.is_multiple_of(2) {
                return Err(format!("a blur needs an odd tap count, not {taps}"));
            }
            Ok(BlurKernel { taps })
        })
    });
    let (scope, mut view) = declared.start().unwrap();
    let builds = scope.builds();
    assert!(scope.wait_until_settled(SETTLE));

    let [failed_first] = builds.of_each_computed_value().try_into().unwrap();
    let ComputedValueDeclared::InRust { holding, at } = failed_first.declared.clone() else {
        panic!(
            "a value `computed` declares is declared in Rust: {:?}",
            failed_first.declared
        );
    };
    assert_eq!(at.file(), file!());
    assert_eq!(at.line(), declared_on);
    assert!(holding.ends_with("BlurKernel"));
    assert!(!failed_first.has_a_value);
    assert_eq!(
        failed_first.last_build,
        LastBuild::Failed {
            builds: 1,
            why: BuildFailure::Returned("a blur needs an odd tap count, not 4".to_string())
        }
    );

    scope.write(|writes| writes.write(taps, 5));
    run_frames_until(&mut view, || kernel.get().taps == 5);
    scope.write(|writes| writes.write(taps, 6));
    assert!(scope.wait_until_settled(SETTLE));
    let [failed_again] = builds.of_each_computed_value().try_into().unwrap();
    assert!(failed_again.has_a_value, "{failed_again:?}");
    assert!(matches!(
        failed_again.last_build,
        LastBuild::Failed {
            builds: 3,
            why: BuildFailure::Returned(_)
        }
    ));
}

/// Mental-revert: a reader that held the scope's slots would keep the built value alive past
/// the drop of its scope and view, to be dropped wherever the reader last went.
#[test]
fn the_builds_of_a_closed_scope_read_none_and_keep_no_value_alive() {
    let alive = Arc::new(AtomicUsize::new(0));
    let mut declared = ScopeBeingDeclared::new();
    let level = declared.input(3_u32);
    let counted = declared.declare(|| {
        let alive = Arc::clone(&alive);
        computed(move || Ok::<_, String>(Counted::new(*level.get(), &alive)))
    });
    let (scope, mut view) = declared.start().unwrap();
    let builds = scope.builds();
    run_frames_until(&mut view, || counted.get().value == 3);
    // The worker hands the value over before it reports it, under the lock settling waits on.
    assert!(scope.wait_until_settled(SETTLE));
    let built: Vec<BuildsOfAComputedValue> = builds.of_each_computed_value();
    assert_eq!(built.len(), 1);
    assert!(built[0].has_a_value);

    drop(scope);
    assert!(builds.of_each_computed_value().is_empty());
    drop(view);
    assert_eq!(
        alive.load(Ordering::SeqCst),
        0,
        "the reader keeps no built value alive"
    );
    assert!(builds.of_each_computed_value().is_empty());
}

/// A build its device refused is built again by the worker on its own, with no write, once the
/// device is free, whether the device was busy or the system could not read its device list.
///
/// Mental-revert: a worker that builds a failed value again only on a write leaves the camera
/// refused for good once the device frees, and this test times out on the frame that reads it.
#[test]
fn a_build_its_device_refused_is_built_again_on_its_own_once_the_device_is_free() {
    for refused_because in [WhyTheDeviceRefused::Busy, WhyTheDeviceRefused::ListNotRead] {
        a_build_refused_for_this_reason_is_built_again_once_the_device_is_free(refused_because);
    }
}

/// A build that returned an error is built again only on a write, never on its own.
#[test]
fn a_build_that_returned_an_error_waits_for_a_write() {
    let errors = Arc::new(AtomicUsize::new(0));
    let mut declared = ScopeBeingDeclared::new();
    let level = declared.input(2_u32);
    let _refused_by_its_value = declared.declare(|| {
        let errors = Arc::clone(&errors);
        computed(move || {
            errors.fetch_add(1, Ordering::SeqCst);
            Err::<u32, _>(format!("level {} is out of range", *level.get()))
        })
    });
    let (scope, _view) = declared.start().unwrap();
    assert!(scope.wait_until_settled(SETTLE));
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(
        errors.load(Ordering::SeqCst),
        1,
        "an error it returned waits for a write"
    );
}

fn a_build_refused_for_this_reason_is_built_again_once_the_device_is_free(
    refused_because: WhyTheDeviceRefused,
) {
    let device_refuses = Arc::new(AtomicBool::new(true));
    let builds_run = Arc::new(AtomicUsize::new(0));
    let mut declared = ScopeBeingDeclared::new();
    let taps = declared.input(5_u32);
    let kernel = declared.declare(|| {
        let device_refuses = Arc::clone(&device_refuses);
        let builds_run = Arc::clone(&builds_run);
        computed_declared_as(
            ComputedValueDeclared::InRust {
                holding: "BlurKernel",
                at: std::panic::Location::caller(),
            },
            move || {
                builds_run.fetch_add(1, Ordering::SeqCst);
                if device_refuses.load(Ordering::SeqCst) {
                    return Err(
                        DeviceRefusal::new(refused_because, "the stub camera refused").into(),
                    );
                }
                Ok(BlurKernel { taps: *taps.get() })
            },
        )
    });
    let (scope, mut view) = declared.start().unwrap();
    let builds = scope.builds();
    assert!(scope.wait_until_settled(SETTLE));
    let [refused] = builds.of_each_computed_value().try_into().unwrap();
    assert!(
        matches!(
            refused.last_build,
            LastBuild::Failed {
                why: BuildFailure::DeviceRefused(DeviceRefusal { why, .. }),
                ..
            } if why == refused_because
        ),
        "{refused:?}"
    );

    device_refuses.store(false, Ordering::SeqCst);
    run_frames_until(&mut view, || {
        kernel.try_get().is_ok_and(|kernel| kernel.taps == 5)
    });
    assert!(builds_run.load(Ordering::SeqCst) >= 2);
    let [built] = builds.of_each_computed_value().try_into().unwrap();
    assert!(
        matches!(built.last_build, LastBuild::Built { .. }),
        "{built:?}"
    );
}

/// A value whose device stops serving it after its build landed, as a camera unplugged while it
/// captures, fails as refused by its device while its previous value keeps serving, and the
/// worker builds it again on its own after the wait, with no write.
///
/// Mental-revert: a value nothing can end after it is built stays `Built`, and its node healthy,
/// while its device serves nothing; one ended but never built again waits for a write for good,
/// and this test times out on the frame that reads the second build.
#[test]
fn a_value_its_device_ends_after_its_build_landed_is_built_again_on_its_own() {
    let ends: Arc<Mutex<Vec<EndOfABuiltValue>>> = Arc::default();
    let builds_run = Arc::new(AtomicUsize::new(0));
    let mut declared = ScopeBeingDeclared::new();
    let capture = declared.declare(|| {
        let ends = Arc::clone(&ends);
        let builds_run = Arc::clone(&builds_run);
        computed(move || {
            let end = the_end_of_the_value_this_build_returns()
                .ok_or("a build has the end of the value it returns")?;
            ends.lock().unwrap().push(end);
            Ok::<_, &str>(builds_run.fetch_add(1, Ordering::SeqCst) + 1)
        })
    });
    let (scope, mut view) = declared.start().unwrap();
    let builds = scope.builds();
    run_frames_until(&mut view, || *capture.get() == 1);
    assert!(scope.wait_until_settled(SETTLE));
    let first_end = ends.lock().unwrap().remove(0);

    assert!(first_end.ended_by_its_device(DeviceRefusal::new(
        WhyTheDeviceRefused::Missing,
        "the stub camera was unplugged",
    )));
    let [ended] = builds.of_each_computed_value().try_into().unwrap();
    assert!(
        ended.has_a_value,
        "the value it ended keeps serving: {ended:?}"
    );
    assert!(
        !ended.building_again,
        "it waits before it builds again: {ended:?}"
    );
    assert_eq!(
        ended.last_build,
        LastBuild::Failed {
            builds: 1,
            why: BuildFailure::DeviceRefused(DeviceRefusal::new(
                WhyTheDeviceRefused::Missing,
                "the stub camera was unplugged",
            )),
        }
    );
    assert!(
        !first_end.ended_by_its_device(DeviceRefusal::new(
            WhyTheDeviceRefused::Missing,
            "a consequence of the first end",
        )),
        "a value already ended is not ended again"
    );

    run_frames_until(&mut view, || *capture.get() == 2);
    assert!(scope.wait_until_settled(SETTLE));
    let [built_again] = builds.of_each_computed_value().try_into().unwrap();
    assert_eq!(built_again.last_build, LastBuild::Built { builds: 2 });
    assert!(
        !first_end.ended_by_its_device(DeviceRefusal::new(
            WhyTheDeviceRefused::Missing,
            "the replaced capture's late end",
        )),
        "the end of a value already replaced ends nothing"
    );
    let second_end = ends.lock().unwrap().remove(0);
    drop(scope);
    assert!(
        !second_end.ended_by_its_device(DeviceRefusal::new(
            WhyTheDeviceRefused::NotPermitted,
            "access was taken back",
        )),
        "the end of a value of a closed scope ends nothing"
    );
}

/// A value whose device stream the runtime ends while its device still serves it, as a capture
/// the runtime could not convert, fails as a stream the runtime ended, not as its device's
/// refusal, and the worker builds it again on its own with the doubling waits: a second after
/// the first end, and twice as long after an end that comes before the value served the longest
/// wait.
///
/// Mental-revert: ending it as a device's refusal shows the node a device that is in fact still
/// there; a value the runtime's end never builds again waits for a write for good, and this test
/// times out on the frame that reads the second build; resetting the wait on each build reopens a
/// stream the runtime keeps ending every second, and the second wait comes in under two seconds.
#[test]
fn a_value_whose_project_the_runtime_ends_is_built_again_on_its_own_with_doubling_waits() {
    let ends: Arc<Mutex<Vec<EndOfABuiltValue>>> = Arc::default();
    let builds_run = Arc::new(AtomicUsize::new(0));
    let mut declared = ScopeBeingDeclared::new();
    let capture = declared.declare(|| {
        let ends = Arc::clone(&ends);
        let builds_run = Arc::clone(&builds_run);
        computed(move || {
            let end = the_end_of_the_value_this_build_returns()
                .ok_or("a build has the end of the value it returns")?;
            ends.lock().unwrap().push(end);
            Ok::<_, &str>(builds_run.fetch_add(1, Ordering::SeqCst) + 1)
        })
    });
    let (scope, mut view) = declared.start().unwrap();
    let builds = scope.builds();
    run_frames_until(&mut view, || *capture.get() == 1);
    assert!(scope.wait_until_settled(SETTLE));

    let first_end = ends.lock().unwrap().remove(0);
    let ended_at = Instant::now();
    assert!(first_end.ended_by_the_runtime("the capture's converter failed"));
    let [ended] = builds.of_each_computed_value().try_into().unwrap();
    assert!(
        ended.has_a_value,
        "the value it ended keeps serving: {ended:?}"
    );
    assert_eq!(
        ended.last_build,
        LastBuild::Failed {
            builds: 1,
            why: BuildFailure::DeviceStreamEndedByTheRuntime(
                "the capture's converter failed".to_owned()
            ),
        }
    );
    run_frames_until(&mut view, || *capture.get() == 2);
    let first_wait = ended_at.elapsed();
    assert!(
        first_wait >= FIRST_DOUBLING_WAIT,
        "built again {first_wait:?} after the first end, before the first wait"
    );

    let second_end = ends.lock().unwrap().remove(0);
    let ended_again_at = Instant::now();
    assert!(second_end.ended_by_the_runtime("the capture's converter failed again"));
    run_frames_until(&mut view, || *capture.get() == 3);
    let second_wait = ended_again_at.elapsed();
    assert!(
        second_wait >= 2 * FIRST_DOUBLING_WAIT,
        "an end soon after the value was built again waits twice as long, not {second_wait:?}"
    );
}

/// A value whose device stream ends while its build is still running, before the build lands, as a
/// capture thread the build started that its device stops serving at once, fails as what ended it
/// as the build lands, and the worker builds it again on its own after the wait; the first build's
/// value is never served.
///
/// Mental-revert: an end that only looks for the build of the value the slot holds finds none
/// while the build runs and is dropped, so the build lands `Built` with a device that serves
/// nothing, its node healthy, and nothing builds it again: the first assert fails, then the frame
/// that reads the second build times out.
#[test]
fn a_value_its_device_stream_ends_before_its_build_landed_fails_and_is_built_again() {
    type EndIt = fn(&EndOfABuiltValue) -> bool;
    let ended_in_its_build: [(BuildFailure, EndIt); 2] = [
        (
            BuildFailure::DeviceRefused(DeviceRefusal::new(
                WhyTheDeviceRefused::Missing,
                "the stub camera was unplugged as it opened",
            )),
            |end| {
                end.ended_by_its_device(DeviceRefusal::new(
                    WhyTheDeviceRefused::Missing,
                    "the stub camera was unplugged as it opened",
                ))
            },
        ),
        (
            BuildFailure::DeviceStreamEndedByTheRuntime(
                "the capture's converter failed as it opened".to_owned(),
            ),
            |end| end.ended_by_the_runtime("the capture's converter failed as it opened"),
        ),
    ];
    for (why, end_it) in ended_in_its_build {
        let builds_run = Arc::new(AtomicUsize::new(0));
        let ended_while_building = Arc::new(AtomicBool::new(false));
        let mut declared = ScopeBeingDeclared::new();
        let capture = declared.declare(|| {
            let builds_run = Arc::clone(&builds_run);
            let ended_while_building = Arc::clone(&ended_while_building);
            computed(move || {
                let end = the_end_of_the_value_this_build_returns()
                    .ok_or("a build has the end of the value it returns")?;
                let build = builds_run.fetch_add(1, Ordering::SeqCst) + 1;
                if build == 1 {
                    let ended = end_it(&end);
                    assert!(!end_it(&end), "a value already ended is not ended again");
                    ended_while_building.store(ended, Ordering::SeqCst);
                }
                Ok::<_, &str>(build)
            })
        });
        let ended_at = Instant::now();
        let (scope, mut view) = declared.start().unwrap();
        let builds = scope.builds();
        let deadline = Instant::now() + SETTLE;
        let ended = loop {
            let [first] = builds.of_each_computed_value().try_into().unwrap();
            if first.last_build != LastBuild::NotYetBuilt {
                break first;
            }
            assert!(Instant::now() < deadline, "the first build never landed");
            std::thread::sleep(Duration::from_millis(1));
        };
        assert!(
            ended_while_building.load(Ordering::SeqCst),
            "an end from inside its build takes"
        );
        assert_eq!(ended.last_build, LastBuild::Failed { builds: 1, why });
        assert!(
            !ended.has_a_value,
            "the ended build's value is never served: {ended:?}"
        );

        run_frames_until(&mut view, || {
            capture.try_get().is_ok_and(|build| *build == 2)
        });
        assert!(
            ended_at.elapsed() >= FIRST_DOUBLING_WAIT,
            "built again before the first wait"
        );
        assert!(scope.wait_until_settled(SETTLE));
        let [built_again] = builds.of_each_computed_value().try_into().unwrap();
        assert_eq!(built_again.last_build, LastBuild::Built { builds: 2 });
    }
}

/// Only a build has the end of a value: a frame, the body and any other thread have none.
#[test]
fn the_end_of_a_value_is_had_only_in_a_build() {
    assert!(the_end_of_the_value_this_build_returns().is_none());
    let mut declared = ScopeBeingDeclared::new();
    let level = declared.input(1_u32);
    let in_the_body = declared.declare(|| {
        let in_the_body = the_end_of_the_value_this_build_returns().is_some();
        let _value = computed(move || Ok::<_, String>(*level.get()));
        in_the_body
    });
    assert!(!in_the_body);
    let (_scope, mut view) = declared.start().unwrap();
    run_frames_until(&mut view, || {
        the_end_of_the_value_this_build_returns().is_none()
    });
}
