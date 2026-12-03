// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use super::SharedAudioWindowStage;
use crate::iceoryx2::audio_window::ResolvedAudioWindowContract;

/// How one port windows what arrives on it.
///
/// `Clone` bumps the stage's `Arc`, which is what lets a read carry the
/// windowing out of the `ports` lock and run a resampler pass with that mutex
/// released.
#[derive(Clone)]
pub(super) enum InstalledInputPortAudioWindowing {
    /// The port declared no window contract. Unchanged in every respect: bags
    /// reach the reader exactly as they were published.
    NotWindowed,
    AwaitingItsDeviceStreamFormat,
    /// The port windows through `stage`, by the contract `resolved_from` names.
    Windowed {
        stage: SharedAudioWindowStage,
        resolved_from: WindowContractResolvedFrom,
    },
}

/// Where the contract a windowed port windows by came from.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum WindowContractResolvedFrom {
    /// The port states its values outright.
    ItsDeclaration,
    /// The port declares `audio_window = match_device`, and the device its node opened last
    /// resolved it to this contract.
    ItsDevice(ResolvedAudioWindowContract),
}

impl InstalledInputPortAudioWindowing {
    /// Whether this port reads through `stage` itself, not one installed since.
    pub(super) fn installs_stage(&self, stage: &SharedAudioWindowStage) -> bool {
        matches!(self, InstalledInputPortAudioWindowing::Windowed { stage: installed, .. } if Arc::ptr_eq(installed, stage))
    }

    /// Whether the port declared a window contract, settled or not.
    pub(super) fn is_windowed(&self) -> bool {
        !matches!(self, InstalledInputPortAudioWindowing::NotWindowed)
    }

    /// Whether the port already windows by `contract`, settled from its device.
    pub(super) fn windows_by_its_device_as(&self, contract: ResolvedAudioWindowContract) -> bool {
        matches!(
            self,
            InstalledInputPortAudioWindowing::Windowed { resolved_from, .. }
                if *resolved_from == WindowContractResolvedFrom::ItsDevice(contract)
        )
    }

    /// Why this port cannot take a contract settled from a device stream, or
    /// `None` when it can: it waits for one, or windows by one that a device
    /// opened anew replaces.
    ///
    /// The state, not a bare bool: the difference between "you declared no
    /// contract" and "you declared its values outright" is the whole of what a
    /// caller needs to fix it.
    pub(super) fn why_it_cannot_be_settled(&self) -> Option<&'static str> {
        match self {
            InstalledInputPortAudioWindowing::AwaitingItsDeviceStreamFormat
            | InstalledInputPortAudioWindowing::Windowed {
                resolved_from: WindowContractResolvedFrom::ItsDevice(_),
                ..
            } => None,
            InstalledInputPortAudioWindowing::NotWindowed => Some("it declares no window contract"),
            InstalledInputPortAudioWindowing::Windowed {
                resolved_from: WindowContractResolvedFrom::ItsDeclaration,
                ..
            } => Some("its contract states its values outright"),
        }
    }
}
