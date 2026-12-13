// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The end of a computed value, taken and used through the table this wheel lends as a device
//! module takes and uses it, over a real scope.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use streamlib_scope::{
    BuildFailure, DeviceRefusal, FrameView, LastBuild, ScopeBeingDeclared, WhyTheDeviceRefused,
    computed,
};
use tatolab_module_sdk::{
    ModuleHostComputedValueEnd, ModuleHostDeviceStoppedServing, ModuleHostWhyTheDeviceRefused,
};

use super::*;

const SETTLE: Duration = Duration::from_secs(5);

fn run_frames_until(view: &mut FrameView, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + SETTLE;
    while view.run_frame(&mut done) != Some(true) {
        assert!(Instant::now() < deadline, "no frame got there");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Mental-revert: a host whose end verb answered OK without ending the build's value leaves the
/// node showing the build as landed while its device has gone.
#[test]
fn the_end_of_a_value_taken_through_the_table_fails_it_as_its_device_refused_once() {
    Python::initialize();
    let module_host = Python::attach(|python| {
        let (source, _destination) = one_wired_link(python, "computedvalueend");
        let (context, _) = full_access_context_recording_escalates(python, source, "source-node");
        module_host_of(&open_module_host_table(&context, &[SOURCE_OUTPUT_PORT], &[]).unwrap())
    });
    assert!(
        module_host.the_end_of_the_value_being_built().is_err(),
        "outside a build there is no value being built"
    );
    let ends: Arc<Mutex<Vec<ModuleHostComputedValueEnd>>> = Arc::default();
    let mut declared = ScopeBeingDeclared::new();
    let opened = declared.declare(|| {
        let ends = Arc::clone(&ends);
        let module_host = module_host.clone();
        computed(move || {
            let end = module_host
                .the_end_of_the_value_being_built()
                .map_err(|refusal| refusal.to_string())?;
            ends.lock().unwrap().push(end);
            Ok::<_, String>(true)
        })
    });
    let (scope, mut view) = declared.start().unwrap();
    let builds = scope.builds();
    run_frames_until(&mut view, || *opened.get());
    assert!(scope.wait_until_settled(SETTLE));
    let end = ends.lock().unwrap().remove(0);

    let unplugged = ModuleHostDeviceStoppedServing {
        why: ModuleHostWhyTheDeviceRefused::Missing,
        words: "the stub microphone was unplugged".to_string(),
    };
    assert!(end.ended_by_its_device(&unplugged).unwrap());
    let [ended] = builds.of_each_computed_value().try_into().unwrap();
    assert_eq!(
        ended.last_build,
        LastBuild::Failed {
            builds: 1,
            why: BuildFailure::DeviceRefused(DeviceRefusal::new(
                WhyTheDeviceRefused::Missing,
                "the stub microphone was unplugged",
            )),
        }
    );
    assert!(
        !end.ended_by_its_device(&unplugged).unwrap(),
        "a value already ended is not ended again"
    );
    drop(end);
    drop(view);
    drop(scope);
}

/// A device module whose stream the host ended, its device still serving it, ends the value
/// through the same end, and the value fails as a stream the runtime ended, not as its device's
/// refusal, once.
///
/// Mental-revert: refuse the ended status as naming no device reason, and the microphone's value
/// stays built while nothing is captured; read it as a missing device, and the node says a
/// device that is still plugged in has gone.
#[test]
fn the_end_of_a_value_whose_project_the_host_ended_fails_it_as_a_project_the_runtime_ended() {
    Python::initialize();
    let module_host = Python::attach(|python| {
        let (source, _destination) = one_wired_link(python, "computedvalueendbythehost");
        let (context, _) = full_access_context_recording_escalates(python, source, "source-node");
        module_host_of(&open_module_host_table(&context, &[SOURCE_OUTPUT_PORT], &[]).unwrap())
    });
    let ends: Arc<Mutex<Vec<ModuleHostComputedValueEnd>>> = Arc::default();
    let mut declared = ScopeBeingDeclared::new();
    let opened = declared.declare(|| {
        let ends = Arc::clone(&ends);
        let module_host = module_host.clone();
        computed(move || {
            let end = module_host
                .the_end_of_the_value_being_built()
                .map_err(|refusal| refusal.to_string())?;
            ends.lock().unwrap().push(end);
            Ok::<_, String>(true)
        })
    });
    let (scope, mut view) = declared.start().unwrap();
    let builds = scope.builds();
    run_frames_until(&mut view, || *opened.get());
    assert!(scope.wait_until_settled(SETTLE));
    let end = ends.lock().unwrap().remove(0);

    assert!(
        end.ended_by_the_host("the capture's block hand-off panicked")
            .unwrap()
    );
    let [ended] = builds.of_each_computed_value().try_into().unwrap();
    assert_eq!(
        ended.last_build,
        LastBuild::Failed {
            builds: 1,
            why: BuildFailure::DeviceStreamEndedByTheRuntime(
                "the capture's block hand-off panicked".to_string()
            ),
        }
    );
    assert!(
        !end.ended_by_the_host("a consequence of the first").unwrap(),
        "a value already ended is not ended again"
    );
    drop(end);
    drop(view);
    drop(scope);
}
