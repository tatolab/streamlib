// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The audio endpoints Windows lists: each input, and each output, whose monitor captures under
//! the output's own id.

use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::ERROR_NOT_FOUND;
use windows::Win32::Media::Audio::{
    DEVICE_STATE_ACTIVE, EDataFlow, IMMDevice, IMMDeviceEnumerator, IMMEndpoint,
    MMDeviceEnumerator, eCapture, eConsole, eRender,
};
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, STGM_READ,
};
use windows::core::{HSTRING, Interface as _, PWSTR};

use crate::core::context::{
    AudioCaptureDevice, AudioCaptureDeviceKind, AudioCaptureDeviceListing, moved_to_the_front,
};
use crate::core::error::WhyTheDeviceRefused;

use super::{WasapiRefusal, WasapiStreamDirection, WhyWasapiRefused};

/// The device a stream opens, and keeps to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum DeviceAStreamOpens {
    /// The device its request named, and no other.
    Named(String),
    /// Whichever device is the system default in its direction.
    TheSystemDefault,
}

impl DeviceAStreamOpens {
    pub(super) fn of_the_request(device_id: Option<&str>) -> Self {
        device_id.map_or(Self::TheSystemDefault, |id| Self::Named(id.to_owned()))
    }
}

/// One endpoint, found and described.
pub(super) struct WindowsAudioEndpoint {
    pub(super) device: IMMDevice,
    pub(super) id: String,
    pub(super) name: String,
    /// An output opened for capture is heard through its monitor.
    pub(super) is_an_output: bool,
}

/// Windows' list of audio endpoints.
pub(super) struct WindowsAudioEndpoints {
    pub(super) enumerator: IMMDeviceEnumerator,
}

// SAFETY: the enumerator is free-threaded, and is only called from the multithreaded apartment the
// backend keeps for the process or an apartment that reaches it directly.
unsafe impl Send for WindowsAudioEndpoints {}
unsafe impl Sync for WindowsAudioEndpoints {}

impl WindowsAudioEndpoints {
    pub(super) fn reach() -> Result<Self, WasapiRefusal> {
        // SAFETY: the class id is a static, and COM is running.
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER) }
            .map(|enumerator| Self { enumerator })
            .map_err(|error| refusal_of_the_list(&error))
    }

    /// The active inputs, then the monitors of the active outputs, each with the default first.
    pub(super) fn list_capture_devices(&self) -> Result<AudioCaptureDeviceListing, WasapiRefusal> {
        let mut devices = self.devices_with_the_default_first(eCapture)?;
        let monitors = self.devices_with_the_default_first(eRender)?;
        let default_output_monitor_device_id = self.default_device_id(eRender);
        devices.extend(monitors);
        Ok(AudioCaptureDeviceListing {
            devices,
            default_output_monitor_device_id,
        })
    }

    fn devices_with_the_default_first(
        &self,
        flow: EDataFlow,
    ) -> Result<Vec<AudioCaptureDevice>, WasapiRefusal> {
        let kind = if flow == eRender {
            AudioCaptureDeviceKind::OutputMonitor
        } else {
            AudioCaptureDeviceKind::Input
        };
        let refused = |error: windows::core::Error| refusal_of_the_list(&error);
        // SAFETY: the enumerator is a live interface.
        let collection = unsafe {
            self.enumerator
                .EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)
        }
        .map_err(refused)?;
        // SAFETY: as above.
        let count = unsafe { collection.GetCount() }.map_err(refused)?;
        let listed = (0..count)
            .filter_map(|index| {
                // SAFETY: an index below the count; an endpoint gone since is left out.
                let device = unsafe { collection.Item(index) }.ok()?;
                let id = id_of(&device).ok()?;
                Some(AudioCaptureDevice::named_or_by_id(
                    id,
                    friendly_name_of(&device),
                    kind,
                ))
            })
            .collect();
        let default_device_id = self.default_device_id(flow);
        Ok(moved_to_the_front(listed, |device: &AudioCaptureDevice| {
            Some(&device.id) == default_device_id.as_ref()
        }))
    }

    /// The id of the system default in `flow`, or `None` while there is none.
    pub(super) fn default_device_id(&self, flow: EDataFlow) -> Option<String> {
        // SAFETY: the enumerator is a live interface.
        unsafe { self.enumerator.GetDefaultAudioEndpoint(flow, eConsole) }
            .and_then(|device| id_of(&device))
            .ok()
    }

    /// The endpoint `device` names now, refused by name where it is not there.
    pub(super) fn find(
        &self,
        device: &DeviceAStreamOpens,
        direction: WasapiStreamDirection,
    ) -> Result<WindowsAudioEndpoint, WasapiRefusal> {
        match device {
            DeviceAStreamOpens::Named(id) => self.find_named(id, direction),
            DeviceAStreamOpens::TheSystemDefault => self.find_the_default(direction),
        }
    }

    fn find_named(
        &self,
        id: &str,
        direction: WasapiStreamDirection,
    ) -> Result<WindowsAudioEndpoint, WasapiRefusal> {
        let missing = |what: &str| {
            WasapiRefusal::of_the_device(
                WhyTheDeviceRefused::Missing,
                format!("audio {} device '{id}' {what}", direction.as_word()),
            )
        };
        // SAFETY: the id is a live string for the call.
        let device = unsafe { self.enumerator.GetDevice(&HSTRING::from(id)) }
            .map_err(|_| missing("is not one Windows lists"))?;
        let name = friendly_name_of(&device).unwrap_or_else(|| id.to_owned());
        // SAFETY: the device is a live interface.
        if unsafe { device.GetState() }.ok() != Some(DEVICE_STATE_ACTIVE) {
            return Err(missing(&format!("({name}) is unplugged or turned off")));
        }
        let is_an_output = device
            .cast::<IMMEndpoint>()
            // SAFETY: the endpoint is a live interface.
            .and_then(|endpoint| unsafe { endpoint.GetDataFlow() })
            .map_err(|error| WasapiRefusal::of_a_call("describing", &name, &error))?
            == eRender;
        if direction == WasapiStreamDirection::Playback && !is_an_output {
            return Err(WasapiRefusal {
                why: WhyWasapiRefused::TheRequest,
                words: format!("audio device '{id}' ({name}) is an input and plays nothing"),
            });
        }
        Ok(WindowsAudioEndpoint {
            device,
            id: id.to_owned(),
            name,
            is_an_output,
        })
    }

    fn find_the_default(
        &self,
        direction: WasapiStreamDirection,
    ) -> Result<WindowsAudioEndpoint, WasapiRefusal> {
        let flow = flow_of(direction);
        // SAFETY: the enumerator is a live interface.
        let device = unsafe { self.enumerator.GetDefaultAudioEndpoint(flow, eConsole) }.map_err(
            |error| {
                if error.code() == ERROR_NOT_FOUND.to_hresult() {
                    WasapiRefusal::of_the_device(
                        WhyTheDeviceRefused::Missing,
                        format!(
                            "Windows has no audio {} device: none is plugged in and turned on",
                            direction.as_word()
                        ),
                    )
                } else {
                    WasapiRefusal::of_a_call("finding", "the default device", &error)
                }
            },
        )?;
        let id = id_of(&device)
            .map_err(|error| WasapiRefusal::of_a_call("naming", "the default device", &error))?;
        Ok(WindowsAudioEndpoint {
            name: friendly_name_of(&device).unwrap_or_else(|| id.clone()),
            id,
            is_an_output: flow == eRender,
            device,
        })
    }
}

/// Which endpoints the system default of `direction` is among.
pub(super) fn flow_of(direction: WasapiStreamDirection) -> EDataFlow {
    match direction {
        WasapiStreamDirection::Capture => eCapture,
        WasapiStreamDirection::Playback => eRender,
    }
}

fn refusal_of_the_list(error: &windows::core::Error) -> WasapiRefusal {
    WasapiRefusal::of_the_device(
        WhyTheDeviceRefused::ListNotRead,
        format!("Windows did not list its audio devices: {error}"),
    )
}

fn id_of(device: &IMMDevice) -> windows::core::Result<String> {
    // SAFETY: the device is a live interface, and the string it allocates is freed below.
    unsafe { device.GetId() }.map(taken_from_com)
}

fn friendly_name_of(device: &IMMDevice) -> Option<String> {
    // SAFETY: live interfaces, a static key, and a string that is freed below.
    unsafe {
        let property = device
            .OpenPropertyStore(STGM_READ)
            .and_then(|store| store.GetValue(&PKEY_Device_FriendlyName))
            .ok()?;
        PropVariantToStringAlloc(&property).ok().map(taken_from_com)
    }
}

/// The text COM allocated, which this frees.
fn taken_from_com(allocated: PWSTR) -> String {
    // SAFETY: COM returned a null-terminated string this now owns.
    let text = unsafe { allocated.to_string() }.unwrap_or_default();
    // SAFETY: allocated with COM's task allocator and freed once.
    unsafe { CoTaskMemFree(Some(allocated.as_ptr().cast())) };
    text
}
