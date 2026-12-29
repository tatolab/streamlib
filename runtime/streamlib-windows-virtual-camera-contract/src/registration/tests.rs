// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

const DLL_PATH: &str = r"C:\Users\ada\AppData\Local\Tatolab\camera\x64\tato_studio_camera.dll";

#[test]
fn the_class_is_the_one_every_registration_names() {
    assert_eq!(
        camera_class_key(),
        r"Software\Classes\CLSID\{C429903D-443B-4828-8C0A-21F63F469EAE}"
    );
}

#[test]
fn the_camera_is_listed_among_the_video_input_devices_after_its_dll_is_named() {
    let entries = entries_registering(DLL_PATH);
    let values: Vec<_> = entries
        .iter()
        .map(|entry| (entry.key.as_str(), entry.value_name))
        .collect();
    let class = r"Software\Classes\CLSID\{C429903D-443B-4828-8C0A-21F63F469EAE}";
    let dll = r"Software\Classes\CLSID\{C429903D-443B-4828-8C0A-21F63F469EAE}\InprocServer32";
    let listing = r"Software\Classes\CLSID\{860BB310-5D01-11D0-BD3B-00A0C911CE86}\Instance\{C429903D-443B-4828-8C0A-21F63F469EAE}";
    assert_eq!(
        values,
        [
            (class, ""),
            (dll, ""),
            (dll, "ThreadingModel"),
            (listing, "CLSID"),
            (listing, "FilterData"),
            (listing, "FriendlyName"),
        ]
    );
    assert_eq!(entries[1].data, RegistryData::Text(DLL_PATH.to_owned()));
    assert_eq!(
        entries[5].data,
        RegistryData::Text("Tato Studio Camera".to_owned())
    );
}

#[test]
fn removing_the_keys_removes_every_entry() {
    let removed = keys_the_camera_is_registered_under();
    for entry in entries_registering(DLL_PATH) {
        assert!(removed.iter().any(|key| entry.key.starts_with(key)));
    }
    let category = r"Software\Classes\CLSID\{860BB310-5D01-11D0-BD3B-00A0C911CE86}";
    assert_eq!(
        keys_shared_with_other_cameras(),
        [format!(r"{category}\Instance"), category.to_owned()]
    );
}

#[test]
fn the_filter_data_is_laid_out_as_the_filter_mapper_reads_it() {
    let data = filter_data();
    let word = |at: usize| u32::from_le_bytes(data[at..at + 4].try_into().unwrap());
    assert_eq!([word(0), word(4), word(8), word(12)], [2, 0x20_0000, 1, 0]);
    assert_eq!(data[16..20], *b"0pi3");
    assert_eq!(word(28), 2, "two media types");
    assert_eq!((&data[40..44], &data[56..60]), (&b"0ty3"[..], &b"1ty3"[..]));
    let video = [
        0x76, 0x69, 0x64, 0x73, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71,
    ];
    for (offsets_at, four_character_code) in [(48, b"YUY2"), (64, b"NV12")] {
        let (major, minor) = (word(offsets_at) as usize, word(offsets_at + 4) as usize);
        assert_eq!(data[major..major + 16], video);
        assert_eq!(data[minor..minor + 4], *four_character_code);
        assert_eq!(data[minor + 4..minor + 16], video[4..]);
    }
    assert_eq!(data.len(), 72 + 3 * 16);
}
