// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

/// The smallest DLL exporting `names`, laid out as the PE format has it.
fn a_dll_exporting(names: &[&str], architecture: ProgramArchitecture) -> Vec<u8> {
    let (machine, magic, data_directories_offset) = match architecture {
        ProgramArchitecture::X64 => (0x8664_u16, 0x20b_u16, 112),
        ProgramArchitecture::X86 => (0x14c, 0x10b, 96),
    };
    const PE_HEADER: usize = 0x40;
    const OPTIONAL_HEADER: usize = PE_HEADER + 24;
    const OPTIONAL_HEADER_BYTES: usize = 240;
    const SECTION_HEADER: usize = OPTIONAL_HEADER + OPTIONAL_HEADER_BYTES;
    const SECTION: usize = 0x200;
    const SECTION_ADDRESS: u32 = 0x1000;
    const EXPORT_DIRECTORY_BYTES: u32 = 40;

    let mut dll = vec![0; 0x400];
    let mut write = |at: usize, bytes: &[u8]| dll[at..at + bytes.len()].copy_from_slice(bytes);
    write(0, b"MZ");
    write(0x3c, &(PE_HEADER as u32).to_le_bytes());
    write(PE_HEADER, b"PE\0\0");
    write(PE_HEADER + 4, &machine.to_le_bytes());
    write(PE_HEADER + 6, &1_u16.to_le_bytes());
    write(
        PE_HEADER + 20,
        &(OPTIONAL_HEADER_BYTES as u16).to_le_bytes(),
    );
    write(OPTIONAL_HEADER, &magic.to_le_bytes());
    let data_directories = OPTIONAL_HEADER + data_directories_offset;
    write(data_directories - 4, &16_u32.to_le_bytes());
    write(data_directories, &SECTION_ADDRESS.to_le_bytes());
    write(data_directories + 4, &0x200_u32.to_le_bytes());
    for (offset, value) in [
        (8, 0x200),
        (12, SECTION_ADDRESS),
        (16, 0x200),
        (20, SECTION as u32),
    ] {
        write(SECTION_HEADER + offset, &value.to_le_bytes());
    }

    let count = names.len() as u32;
    let functions = EXPORT_DIRECTORY_BYTES;
    let name_pointers = functions + count * 4;
    let ordinals = name_pointers + count * 4;
    for (offset, value) in [
        (16, 1),
        (20, count),
        (24, count),
        (28, SECTION_ADDRESS + functions),
        (32, SECTION_ADDRESS + name_pointers),
        (36, SECTION_ADDRESS + ordinals),
    ] {
        write(SECTION + offset, &value.to_le_bytes());
    }
    let mut next_name = ordinals + count * 2;
    for (index, name) in names.iter().enumerate() {
        write(
            SECTION + name_pointers as usize + index * 4,
            &(SECTION_ADDRESS + next_name).to_le_bytes(),
        );
        write(
            SECTION + ordinals as usize + index * 2,
            &(index as u16).to_le_bytes(),
        );
        write(SECTION + next_name as usize, name.as_bytes());
        next_name += name.len() as u32 + 1;
    }
    dll
}

#[test]
fn a_dll_exporting_what_com_looks_for_is_taken_for_its_own_architecture_alone() {
    for (architecture, the_other) in [
        (ProgramArchitecture::X64, ProgramArchitecture::X86),
        (ProgramArchitecture::X86, ProgramArchitecture::X64),
    ] {
        let dll = a_dll_exporting(&EXPORTS_COM_LOOKS_FOR, architecture);
        refuse_a_dll_com_finds_nothing_in(&dll, architecture).unwrap();
        refuse_a_dll_com_finds_nothing_in(&dll, the_other).unwrap_err();
    }
}

#[test]
fn a_32_bit_dll_whose_exports_are_decorated_is_refused_naming_the_one_missing() {
    let dll = a_dll_exporting(
        &["DllCanUnloadNow", "_DllGetClassObject@12"],
        ProgramArchitecture::X86,
    );
    let refusal = refuse_a_dll_com_finds_nothing_in(&dll, ProgramArchitecture::X86)
        .unwrap_err()
        .to_string();
    assert!(refusal.contains("no DllGetClassObject"), "{refusal}");
}

#[test]
fn the_dll_is_found_among_what_cargo_built() {
    let messages = r#"{"reason":"compiler-artifact","filenames":["/t/release/libwindows.rlib"]}
not a message
{"reason":"compiler-artifact","filenames":["/t/release/tato_studio_camera.dll.lib","/t/release/tato_studio_camera.dll"]}
{"reason":"build-finished","success":true}"#;
    assert_eq!(
        the_dll_cargo_built(messages).unwrap(),
        PathBuf::from("/t/release/tato_studio_camera.dll")
    );
    the_dll_cargo_built(r#"{"reason":"build-finished","success":false}"#).unwrap_err();
}
