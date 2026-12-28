// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The registry entries that list the camera for one person, no administrator asked.
//!
//! DirectShow's device list and COM both read `HKEY_CLASSES_ROOT`, the view of the machine's
//! classes with the person's own, under `HKEY_CURRENT_USER\Software\Classes`, laid over them. A
//! program run as administrator reads the machine's alone, so it does not list this camera. Windows
//! keeps the entries 32-bit programs read apart from those 64-bit ones read, so each view names
//! the DLL built for it.

/// The camera's class: what COM finds its DLL by. Fixed, as every registration ever made names it.
pub const TATO_STUDIO_CAMERA_CLASS_ID: u128 = 0xc429903d_443b_4828_8c0a_21f63f469eae;

/// `CLSID_VideoInputDeviceCategory`, whose instances are the cameras DirectShow lists.
const VIDEO_INPUT_DEVICE_CATEGORY: u128 = 0x860bb310_5d01_11d0_bd3b_00a0c911ce86;
const MEDIA_TYPE_VIDEO: u128 = 0x73646976_0000_0010_8000_00aa00389b71;
/// A FourCC's media subtype is `MEDIATYPE_Video` with its first field replaced.
const MEDIA_SUBTYPE_YUY2: u128 = 0x32595559_0000_0010_8000_00aa00389b71;
const MEDIA_SUBTYPE_NV12: u128 = 0x3231564e_0000_0010_8000_00aa00389b71;

/// The folder of the runtime unit that carries the DLLs, one folder per architecture inside it.
pub const CAMERA_DLLS_FOLDER_IN_THE_RUNTIME_UNIT: &str = "lib/tatolab/virtual-camera";

/// The camera DLL's file name, in each architecture's folder.
pub const CAMERA_DLL_FILE_NAME: &str = "tato_studio_camera.dll";

/// Which programs a DLL loads into, and the registry view they read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgramArchitecture {
    X64,
    X86,
}

impl ProgramArchitecture {
    pub const EVERY: [Self; 2] = [Self::X64, Self::X86];

    /// The folder the DLL built for these programs sits in.
    pub fn folder_name(self) -> &'static str {
        match self {
            Self::X64 => "x64",
            Self::X86 => "x86",
        }
    }
}

/// A value of a registry key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistryData {
    Text(String),
    Binary(Vec<u8>),
}

/// One value to write under `HKEY_CURRENT_USER`; an empty `value_name` is the key's default one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryEntry {
    pub key: String,
    pub value_name: &'static str,
    pub data: RegistryData,
}

/// `id` as the registry spells it: `{C429903D-443B-…}`.
fn braced(id: u128) -> String {
    let digits = format!("{id:032X}");
    format!(
        "{{{}-{}-{}-{}-{}}}",
        &digits[..8],
        &digits[8..12],
        &digits[12..16],
        &digits[16..20],
        &digits[20..]
    )
}

/// The key COM finds the camera's DLL under.
pub fn camera_class_key() -> String {
    format!(
        r"Software\Classes\CLSID\{}",
        braced(TATO_STUDIO_CAMERA_CLASS_ID)
    )
}

/// The key whose default value is the DLL's path.
pub fn camera_dll_path_key() -> String {
    format!(r"{}\InprocServer32", camera_class_key())
}

fn video_input_device_category_key() -> String {
    format!(
        r"Software\Classes\CLSID\{}",
        braced(VIDEO_INPUT_DEVICE_CATEGORY)
    )
}

fn video_input_devices_key() -> String {
    format!(r"{}\Instance", video_input_device_category_key())
}

/// The key that lists the camera among DirectShow's.
pub fn camera_listing_key() -> String {
    format!(
        r"{}\{}",
        video_input_devices_key(),
        braced(TATO_STUDIO_CAMERA_CLASS_ID)
    )
}

/// The keys above the listing, innermost first, which registration makes where no other camera of
/// this user's has: each removed only while nothing else is in it.
pub fn keys_shared_with_other_cameras() -> [String; 2] {
    [video_input_devices_key(), video_input_device_category_key()]
}

/// The keys registration makes, each removed with everything under it: the listing first, so no
/// program lists a camera whose class is gone.
pub fn keys_the_camera_is_registered_under() -> [String; 2] {
    [camera_listing_key(), camera_class_key()]
}

/// Every value that registers the DLL at `dll_path`, in the order to write them: the listing last,
/// so no program lists a camera whose DLL is not named yet.
pub fn entries_registering(dll_path: &str) -> Vec<RegistryEntry> {
    let text = |key: String, value_name, text: &str| RegistryEntry {
        key,
        value_name,
        data: RegistryData::Text(text.to_owned()),
    };
    let camera_name = crate::TATO_STUDIO_CAMERA_NAME;
    vec![
        text(camera_class_key(), "", camera_name),
        text(camera_dll_path_key(), "", dll_path),
        text(camera_dll_path_key(), "ThreadingModel", "Both"),
        text(
            camera_listing_key(),
            "CLSID",
            &braced(TATO_STUDIO_CAMERA_CLASS_ID),
        ),
        RegistryEntry {
            key: camera_listing_key(),
            value_name: "FilterData",
            data: RegistryData::Binary(filter_data()),
        },
        text(camera_listing_key(), "FriendlyName", camera_name),
    ]
}

/// What `IFilterMapper2::RegisterFilter` writes for a filter with one output pin of YUY2 and NV12:
/// a header, the pin, its media types by the offsets of their identifiers, then the identifiers.
fn filter_data() -> Vec<u8> {
    const FORMAT_VERSION: u32 = 2;
    /// `MERIT_DO_NOT_USE`: no program is given the camera without asking for it.
    const MERIT: u32 = 0x0020_0000;
    const PINS: u32 = 1;
    const PIN_IS_AN_OUTPUT: u32 = 8;
    const HEADER_BYTES: u32 = 16;
    const PIN_BYTES: u32 = 24;
    const MEDIA_TYPE_BYTES: u32 = 16;
    let identifiers = [MEDIA_TYPE_VIDEO, MEDIA_SUBTYPE_YUY2, MEDIA_SUBTYPE_NV12];
    let media_types = [(0, 1), (0, 2)];
    let first_identifier = HEADER_BYTES + PIN_BYTES + media_types.len() as u32 * MEDIA_TYPE_BYTES;

    let mut data = Vec::new();
    let mut words = |words: &[u32]| {
        for word in words {
            data.extend(word.to_le_bytes());
        }
    };
    words(&[FORMAT_VERSION, MERIT, PINS, 0]);
    words(&[
        u32::from_le_bytes(*b"0pi3"),
        PIN_IS_AN_OUTPUT,
        0,
        media_types.len() as u32,
        0,
        0,
    ]);
    for (index, (major, minor)) in media_types.into_iter().enumerate() {
        words(&[
            u32::from_le_bytes([b'0' + index as u8, b't', b'y', b'3']),
            0,
            first_identifier + major * 16,
            first_identifier + minor * 16,
        ]);
    }
    for identifier in identifiers {
        data.extend(((identifier >> 96) as u32).to_le_bytes());
        data.extend(((identifier >> 80) as u16).to_le_bytes());
        data.extend(((identifier >> 64) as u16).to_le_bytes());
        data.extend((identifier as u64).to_be_bytes());
    }
    data
}

#[cfg(test)]
mod tests;
