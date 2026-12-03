// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn each_answer_without_the_device_names_its_state() {
    let now = Instant::now();
    let long_ago = now - DEVICE_APPEARS_WITHIN - Duration::from_secs(1);
    for (answer, expected_state) in [
        (
            ActivationAnswer::NotAsked,
            TatoStudioCameraStateOnTheWire::NotCarried,
        ),
        (
            ActivationAnswer::Asked,
            TatoStudioCameraStateOnTheWire::TurningOn,
        ),
        (
            ActivationAnswer::WaitingForApproval,
            TatoStudioCameraStateOnTheWire::WaitingForApproval,
        ),
        (
            ActivationAnswer::On(now),
            TatoStudioCameraStateOnTheWire::TurningOn,
        ),
        (
            ActivationAnswer::On(long_ago),
            TatoStudioCameraStateOnTheWire::NotRunning,
        ),
        (
            ActivationAnswer::OnAfterTheNextRestart,
            TatoStudioCameraStateOnTheWire::WaitingForRestart,
        ),
        (
            ActivationAnswer::Refused("Move it".to_owned()),
            TatoStudioCameraStateOnTheWire::Refused {
                because: "Move it".to_owned(),
            },
        ),
    ] {
        assert_eq!(
            state_without_the_device(&answer, now),
            expected_state,
            "{answer:?}"
        );
    }
}

#[test]
fn a_camera_that_needs_the_person_says_what_to_do() {
    assert_eq!(
        what_the_person_does_in(&TatoStudioCameraStateOnTheWire::WaitingForApproval),
        "Allow it in System Settings › General › Login Items & Extensions › Camera Extensions, \
         then open the project again"
    );
    assert_eq!(
        what_the_person_does_in(&TatoStudioCameraStateOnTheWire::WaitingForRestart),
        "Restart your Mac to finish turning it on, then open the project again"
    );
    assert_eq!(
        what_the_person_does_in(&TatoStudioCameraStateOnTheWire::NotRunning),
        "macOS did not start it. Turn it off and on again in System Settings › General › Login \
         Items & Extensions › Camera Extensions, then open the project again"
    );
}

#[test]
fn an_extension_on_without_its_device_reads_as_not_running() {
    // Mental revert: read it as turning on, and the person waits for a camera macOS never
    // starts instead of being told to turn it off and on in System Settings.
    assert_eq!(
        state_without_the_device(&ActivationAnswer::OnWithoutItsDevice, Instant::now()),
        TatoStudioCameraStateOnTheWire::NotRunning
    );
}
