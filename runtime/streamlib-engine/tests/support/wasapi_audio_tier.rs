// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a test of the WASAPI arm needs of the machine.

use streamlib_engine::core::context::{SharedAudioDeviceBackend, probe_audio_device_backend};

use crate::rig_only_capability_skip::{RigOnlyCapability, skip_because_this_machine_lacks};

/// The arm the chain chose, with the id of the default output, or `None`, printing the skip line.
pub(crate) fn the_wasapi_arm_and_its_default_output_or_skip()
-> Option<(SharedAudioDeviceBackend, String)> {
    let backend = probe_audio_device_backend();
    let device_id = (backend.backend_name() == "wasapi")
        .then(|| {
            backend
                .list_capture_devices()
                .expect("Windows lists its audio devices")
                .default_output_monitor_device_id
        })
        .flatten();
    if device_id.is_none() {
        skip_because_this_machine_lacks(RigOnlyCapability::AudioDevice);
    }
    Some((backend, device_id?))
}
