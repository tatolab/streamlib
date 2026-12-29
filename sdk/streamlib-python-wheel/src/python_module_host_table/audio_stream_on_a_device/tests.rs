// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use tatolab_module_sdk::module_host_table_abi::{
    MODULE_HOST_TABLE_STATUS_DEVICE_BUSY, MODULE_HOST_TABLE_STATUS_DEVICE_MISSING,
};

use super::*;

#[test]
fn a_project_given_up_stops_once_and_runs_nothing_after() {
    let on_a_device = AudioStreamOnADevice::opened_on(Some("hw:1".to_owned()), Box::new(0_u32));

    on_a_device.give_its_device_up(|stops| *stops += 1);
    on_a_device.give_its_device_up(|_| panic!("a stream given up stops once"));

    assert_eq!(on_a_device.while_it_holds_its_device(|_| ()), None);
}

#[test]
fn a_stream_is_on_the_device_it_was_opened_on_and_on_no_other() {
    let on_the_default = AudioStreamOnADevice::opened_on(None, Box::new(()));
    let on_a_named_one = AudioStreamOnADevice::opened_on(Some("hw:1".to_owned()), Box::new(()));

    assert!(on_the_default.is_on(None));
    assert!(!on_the_default.is_on(Some("hw:1")));
    assert!(on_a_named_one.is_on(Some("hw:1")));
    assert!(!on_a_named_one.is_on(None));
}

/// Mental-revert: answering busy for both, a device another program took leaves its node silent for
/// good, since a module takes busy for a later open of its own.
#[test]
fn busy_is_answered_for_a_stream_taken_over_and_for_no_device_another_program_holds() {
    let mut error_message = ModuleHostTableErrorMessage::empty();
    let held_elsewhere = DeviceStreamFailureReason::of_its_device(
        WhyTheDeviceRefused::Busy,
        "another program holds it",
    );

    // SAFETY: the message outlives each call.
    let (taken_over, held) = unsafe {
        (
            the_liveness_of_an_audio_stream("capture", true, None, &mut error_message),
            the_liveness_of_an_audio_stream(
                "capture",
                false,
                Some(held_elsewhere),
                &mut error_message,
            ),
        )
    };

    assert_eq!(taken_over, MODULE_HOST_TABLE_STATUS_DEVICE_BUSY);
    assert_eq!(held, MODULE_HOST_TABLE_STATUS_DEVICE_MISSING);
    assert!(
        error_message.message().contains("another program holds it"),
        "{}",
        error_message.message()
    );
}
