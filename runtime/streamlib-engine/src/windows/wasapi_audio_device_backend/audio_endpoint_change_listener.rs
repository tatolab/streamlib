// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Windows' word that the system default device moved, turned into an event a stream waits on.

use std::os::windows::io::OwnedHandle;
use std::sync::Arc;

use streamlib_runtime_client_contract::windows_event::signal_the_event;
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::{
    DEVICE_STATE, EDataFlow, ERole, IMMNotificationClient, IMMNotificationClient_Impl, eConsole,
};
use windows::core::{PCWSTR, implement};

use super::audio_endpoints::WindowsAudioEndpoints;

#[implement(IMMNotificationClient)]
struct SignalsWhenTheDefaultMoves {
    flow: EDataFlow,
    the_default_moved: Arc<OwnedHandle>,
}

impl IMMNotificationClient_Impl for SignalsWhenTheDefaultMoves_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnDeviceAdded(&self, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnDeviceRemoved(&self, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnDefaultDeviceChanged(
        &self,
        flow: EDataFlow,
        role: ERole,
        _: &PCWSTR,
    ) -> windows::core::Result<()> {
        if flow == self.flow && role == eConsole {
            signal_the_event(&self.the_default_moved)?;
        }
        Ok(())
    }

    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> windows::core::Result<()> {
        Ok(())
    }
}

/// Signals its event each time the default device in one direction moves, until it is dropped.
pub(super) struct SystemDefaultDeviceListener {
    endpoints: Arc<WindowsAudioEndpoints>,
    registered: IMMNotificationClient,
}

// SAFETY: the registered object is this module's own, holds only thread-safe values, and Windows
// already calls it from its own threads.
unsafe impl Send for SystemDefaultDeviceListener {}

impl SystemDefaultDeviceListener {
    pub(super) fn listen(
        endpoints: &Arc<WindowsAudioEndpoints>,
        flow: EDataFlow,
        the_default_moved: Arc<OwnedHandle>,
    ) -> windows::core::Result<Self> {
        let registered: IMMNotificationClient = SignalsWhenTheDefaultMoves {
            flow,
            the_default_moved,
        }
        .into();
        // SAFETY: both are live interfaces; the drop below unregisters it.
        unsafe {
            endpoints
                .enumerator
                .RegisterEndpointNotificationCallback(&registered)
        }?;
        Ok(Self {
            endpoints: Arc::clone(endpoints),
            registered,
        })
    }
}

impl Drop for SystemDefaultDeviceListener {
    fn drop(&mut self) {
        // SAFETY: registered once, by `listen`.
        let _ = unsafe {
            self.endpoints
                .enumerator
                .UnregisterEndpointNotificationCallback(&self.registered)
        };
    }
}
