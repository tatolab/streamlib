// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Why a node failed: one cause for each way the runtime fails a node, each answered as a
//! diagnostic kind of its own, with the runtime's words for it and the recovery that kind takes,
//! which also says what makes the node anew in place.

use streamlib_runtime_client_contract::local_api_wire_contract::{
    DiagnosticKindOnTheWire, DiagnosticRecoveryOnTheWire,
};

use crate::core::error::{Error, PrivacyGatedCaptureDevice, WhyTheDeviceRefused};

/// What failed a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NodeFailureCause {
    /// Its type is not one its project's node code describes, so it is held as its document
    /// writes it and runs nothing.
    TypeNotDescribed,
    /// It runs its own callbacks, and its `start()` returned an error.
    StartFailed,
    /// It said it failed.
    FailedItself,
    /// Its helper process stopped answering the engine and did not exit.
    HelperProcessStoppedAnswering,
    /// Its helper process died too many times in a row, each soon after it started.
    HelperProcessKeepsDying,
    /// Its helper process died, and too many times in a row a new one could not be started.
    HelperProcessNotRestarted,
    /// It paces its own callbacks in a project whose clock steps.
    PacesItselfInASteppedClock,
    /// Its `setup()` returned an error.
    SetupRefused,
    /// Its `setup()` needs this capture device, whose access was never asked for.
    CaptureDeviceAccessNeverAskedFor(PrivacyGatedCaptureDevice),
    /// Its `setup()` was refused by its device, for this reason.
    DeviceRefused(WhyTheDeviceRefused),
    /// An input port that takes its format from its device's project had none once every
    /// computed value of its node had its first value.
    DeviceStreamFormatNeverSettled,
    /// Its isolation tier gives no full access, which its in-process setup or start needs.
    IsolationTierUntrusted,
    /// It is a shader node that reads its own Image through the shader nodes it feeds.
    ShaderNodeInACycle,
    /// Its thread panicked.
    Panicked,
    /// It works on the GPU, which is lost, so nothing makes it anew.
    TheGpuIsLost,
}

impl NodeFailureCause {
    /// Every cause answered as a kind of its own, for the tests that read each one's:
    /// [`Self::TheGpuIsLost`] is answered as [`Self::FailedItself`] is.
    #[cfg(test)]
    pub(crate) const EVERY: [Self; 17] = [
        Self::TypeNotDescribed,
        Self::StartFailed,
        Self::FailedItself,
        Self::HelperProcessStoppedAnswering,
        Self::HelperProcessKeepsDying,
        Self::HelperProcessNotRestarted,
        Self::PacesItselfInASteppedClock,
        Self::SetupRefused,
        Self::CaptureDeviceAccessNeverAskedFor(PrivacyGatedCaptureDevice::Camera),
        Self::DeviceRefused(WhyTheDeviceRefused::Missing),
        Self::DeviceRefused(WhyTheDeviceRefused::Busy),
        Self::DeviceRefused(WhyTheDeviceRefused::NotPermitted),
        Self::DeviceRefused(WhyTheDeviceRefused::ListNotRead),
        Self::DeviceStreamFormatNeverSettled,
        Self::IsolationTierUntrusted,
        Self::ShaderNodeInACycle,
        Self::Panicked,
    ];

    /// The cause of a node failed for `setup_refusal`, its `setup()`'s error.
    pub fn of_the_setup_refusal(setup_refusal: &Error) -> Self {
        match setup_refusal {
            Error::CaptureDeviceAccessNeverAskedFor { device, .. } => {
                Self::CaptureDeviceAccessNeverAskedFor(*device)
            }
            Error::DeviceRefused(refusal) => Self::DeviceRefused(refusal.why),
            _ => Self::SetupRefused,
        }
    }

    /// Whether the cause lies outside the graph, so the runtime makes the node anew by itself,
    /// waiting twice as long after each failure; read from the recovery its kind takes, so the
    /// two never disagree.
    pub fn is_retried_by_the_runtime(self) -> bool {
        self.on_the_wire().recovery() == DiagnosticRecoveryOnTheWire::WaitWhileTheRuntimeRetries
    }

    /// Whether a change of an input or a link of the node, or a reload keeping it, makes it anew
    /// in place: every cause but a type no node code describes, which has nothing to build, a
    /// shader node in a cycle, which the compile placing its island leaves unbuilt until a link
    /// breaks the cycle, and the lost GPU.
    pub fn is_made_anew_by_an_edit(self) -> bool {
        !matches!(
            self,
            Self::TypeNotDescribed | Self::ShaderNodeInACycle | Self::TheGpuIsLost
        )
    }

    /// The diagnostic kind a node failed for this cause is answered as.
    pub const fn on_the_wire(self) -> DiagnosticKindOnTheWire {
        match self {
            Self::TypeNotDescribed => DiagnosticKindOnTheWire::NodeTypeNotDescribed,
            Self::StartFailed => DiagnosticKindOnTheWire::NodeStartFailed,
            Self::FailedItself | Self::TheGpuIsLost => DiagnosticKindOnTheWire::NodeFailedItself,
            Self::HelperProcessStoppedAnswering => {
                DiagnosticKindOnTheWire::HelperProcessStoppedAnswering
            }
            Self::HelperProcessKeepsDying => DiagnosticKindOnTheWire::HelperProcessKeepsDying,
            Self::HelperProcessNotRestarted => DiagnosticKindOnTheWire::HelperProcessNotRestarted,
            Self::PacesItselfInASteppedClock => {
                DiagnosticKindOnTheWire::NodePacesItselfInASteppedClock
            }
            Self::SetupRefused => DiagnosticKindOnTheWire::NodeSetupRefused,
            Self::CaptureDeviceAccessNeverAskedFor(_) => {
                DiagnosticKindOnTheWire::CaptureDeviceAccessNeverAskedFor
            }
            Self::DeviceRefused(why) => the_kind_of_a_device_refusal(why),
            Self::DeviceStreamFormatNeverSettled => {
                DiagnosticKindOnTheWire::DeviceStreamFormatNeverSettled
            }
            Self::IsolationTierUntrusted => DiagnosticKindOnTheWire::NodeIsolationTierUntrusted,
            Self::ShaderNodeInACycle => DiagnosticKindOnTheWire::ShaderNodeInACycle,
            Self::Panicked => DiagnosticKindOnTheWire::NodePanicked,
        }
    }
}

/// Why a node failed: its cause, in the runtime's words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeFailure {
    /// What failed it.
    pub cause: NodeFailureCause,
    /// The runtime's words for it.
    pub words: String,
}

/// The diagnostic kind a device's refusal for `why` is answered as, from a node's setup or the
/// build of one of its computed values.
pub(crate) const fn the_kind_of_a_device_refusal(
    why: WhyTheDeviceRefused,
) -> DiagnosticKindOnTheWire {
    match why {
        WhyTheDeviceRefused::Missing => DiagnosticKindOnTheWire::DeviceMissing,
        WhyTheDeviceRefused::Busy => DiagnosticKindOnTheWire::DeviceBusy,
        WhyTheDeviceRefused::NotPermitted => DiagnosticKindOnTheWire::DeviceNotPermitted,
        WhyTheDeviceRefused::ListNotRead => DiagnosticKindOnTheWire::DeviceListNotRead,
    }
}

#[cfg(test)]
mod tests;
