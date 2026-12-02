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
         then play again"
    );
    assert_eq!(
        what_the_person_does_in(&TatoStudioCameraStateOnTheWire::WaitingForRestart),
        "Restart your Mac to finish turning it on, then play again"
    );
    assert_eq!(
        what_the_person_does_in(&TatoStudioCameraStateOnTheWire::NotRunning),
        "macOS did not start it. Turn it off and on again in System Settings › General › Login \
         Items & Extensions › Camera Extensions, then play again"
    );
}

#[test]
fn turning_it_off_and_on_again_reads_as_turning_on_and_a_failed_try_as_not_running() {
    let now = Instant::now();
    assert_eq!(
        state_without_the_device(&ActivationAnswer::TurningOffAndOnAgain, now),
        TatoStudioCameraStateOnTheWire::TurningOn
    );
    assert_eq!(
        state_without_the_device(&ActivationAnswer::OnWithoutItsDevice, now),
        TatoStudioCameraStateOnTheWire::NotRunning
    );
}
