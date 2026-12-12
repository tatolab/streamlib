// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A project listing's engine values as the wire names them.

use streamlib::sdk::error::PrivacyGatedCaptureDevice;
use streamlib::sdk::runtime::{
    OpenProjectListingState, ProjectLifecycleActionStep, ProjectLocation,
};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    CaptureDeviceOnTheWire, ListedProjectState, ProjectActionStepOnTheWire,
    ProjectLocationOnTheWire,
};

pub(crate) fn project_location_on_the_wire(
    project_location: ProjectLocation,
) -> ProjectLocationOnTheWire {
    ProjectLocationOnTheWire {
        project_directory: project_location.project_directory,
        project: project_location.project,
    }
}

pub(crate) fn listed_project_state_on_the_wire(
    state: OpenProjectListingState,
) -> ListedProjectState {
    match state {
        OpenProjectListingState::Running => ListedProjectState::Running,
        OpenProjectListingState::Failed => ListedProjectState::Failed,
        OpenProjectListingState::Preparing => ListedProjectState::Preparing,
        OpenProjectListingState::Closing => ListedProjectState::Closing,
        OpenProjectListingState::Closed => ListedProjectState::Closed,
    }
}

pub(super) fn capture_device_on_the_wire(
    device: PrivacyGatedCaptureDevice,
) -> CaptureDeviceOnTheWire {
    match device {
        PrivacyGatedCaptureDevice::Camera => CaptureDeviceOnTheWire::Camera,
        PrivacyGatedCaptureDevice::Microphone => CaptureDeviceOnTheWire::Microphone,
    }
}

pub(crate) fn project_action_step_on_the_wire(
    step: ProjectLifecycleActionStep,
) -> ProjectActionStepOnTheWire {
    match step {
        ProjectLifecycleActionStep::MakingTheVenv => ProjectActionStepOnTheWire::MakingTheVenv,
        ProjectLifecycleActionStep::ReadingTheGraphDocuments => {
            ProjectActionStepOnTheWire::ReadingTheGraphDocuments
        }
        ProjectLifecycleActionStep::Starting => ProjectActionStepOnTheWire::Starting,
        ProjectLifecycleActionStep::Unloading => ProjectActionStepOnTheWire::Unloading,
    }
}
