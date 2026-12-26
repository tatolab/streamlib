// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

fn names(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

fn a_program(path: &str, dlls_it_needs: &[&str]) -> ProgramOfTheUnit {
    ProgramOfTheUnit {
        path: path.to_owned(),
        dlls_it_needs: names(dlls_it_needs),
        files_windows_finds_for_it: names(&["slang-compiler.dll", "slang-glslang.dll"]),
        is_loaded_by_python: path.ends_with(".pyd"),
    }
}

#[test]
fn a_program_needing_only_windows_and_the_file_beside_it_is_taken() {
    refuse_a_program_needing_a_dll_nothing_supplies(&[a_program(
        "bin\\tatolabd.exe",
        &[
            "kernel32.dll",
            "api-ms-win-core-synch-l1-2-0.dll",
            "slang-compiler.dll",
        ],
    )])
    .unwrap();
}

#[test]
fn a_program_needing_visual_studios_runtime_is_refused_naming_both() {
    let refusal = refuse_a_program_needing_a_dll_nothing_supplies(&[
        a_program("bin\\tatolab.exe", &["kernel32.dll"]),
        a_program("bin\\tatolabd.exe", &["kernel32.dll", "vcruntime140.dll"]),
    ])
    .unwrap_err()
    .to_string();

    assert!(
        refusal.contains("bin\\tatolabd.exe needs vcruntime140.dll"),
        "{refusal}"
    );
    assert!(!refusal.contains("bin\\tatolab.exe"), "{refusal}");
}

#[test]
fn an_extension_module_may_need_what_python_loads_and_no_more() {
    let python_and_its_runtime = ["python3.dll", "vcruntime140.dll"];
    refuse_a_program_needing_a_dll_nothing_supplies(&[a_program(
        "_engine.pyd",
        &python_and_its_runtime,
    )])
    .unwrap();

    let refusal = refuse_a_program_needing_a_dll_nothing_supplies(&[a_program(
        "_engine.pyd",
        &["python3.dll", "msvcp140.dll"],
    )])
    .unwrap_err()
    .to_string();
    assert!(
        refusal.contains("_engine.pyd needs msvcp140.dll"),
        "{refusal}"
    );
}

#[test]
fn a_module_its_package_does_without_may_lack_the_dll_it_is_for_and_no_other() {
    let thread_pool_over_tbb = "numba.whl/numba/np/ufunc/tbbpool.cp312-win_amd64.pyd";
    refuse_a_program_needing_a_dll_nothing_supplies(&[a_program(
        thread_pool_over_tbb,
        &["tbb12.dll"],
    )])
    .unwrap();
    refuse_a_program_needing_a_dll_nothing_supplies(&[a_program(
        thread_pool_over_tbb,
        &["tbb12.dll", "msvcp140.dll"],
    )])
    .unwrap_err();
}

#[test]
fn a_unit_holding_no_program_is_refused() {
    let runtime_unit_root = tempfile::tempdir().unwrap();
    std::fs::write(runtime_unit_root.path().join("build-profile"), "debug\n").unwrap();
    assert!(run(runtime_unit_root.path(), runtime_unit_root.path()).is_err());
}

#[test]
fn a_file_named_as_a_program_that_is_none_is_refused_by_name() {
    let runtime_unit_root = tempfile::tempdir().unwrap();
    std::fs::write(runtime_unit_root.path().join("tatolabd.exe"), "#!/bin/sh\n").unwrap();
    let refusal = format!(
        "{:#}",
        run(runtime_unit_root.path(), runtime_unit_root.path()).unwrap_err()
    );
    assert!(refusal.contains("tatolabd.exe"), "{refusal}");
}

/// The smallest 64-bit Windows DLL whose import table names `dll`, laid out as the PE format has it.
fn an_extension_module_linked_to(dll: &str) -> Vec<u8> {
    const PE_HEADER: usize = 0x40;
    const OPTIONAL_HEADER: usize = PE_HEADER + 24;
    const OPTIONAL_HEADER_BYTES: usize = 240;
    const SECTION_HEADER: usize = OPTIONAL_HEADER + OPTIONAL_HEADER_BYTES;
    const SECTION: usize = 0x200;
    const SECTION_ADDRESS: u32 = 0x1000;
    const IMPORT_DESCRIPTORS_BYTES: u32 = 40;

    let mut program = vec![0; 0x400];
    let mut write = |at: usize, bytes: &[u8]| program[at..at + bytes.len()].copy_from_slice(bytes);
    write(0, b"MZ");
    write(0x3c, &(PE_HEADER as u32).to_le_bytes());
    write(PE_HEADER, b"PE\0\0");
    write(PE_HEADER + 4, &0x8664_u16.to_le_bytes());
    write(PE_HEADER + 6, &1_u16.to_le_bytes());
    write(
        PE_HEADER + 20,
        &(OPTIONAL_HEADER_BYTES as u16).to_le_bytes(),
    );
    write(OPTIONAL_HEADER, &0x20b_u16.to_le_bytes());
    write(OPTIONAL_HEADER + 108, &16_u32.to_le_bytes());
    let import_directory = OPTIONAL_HEADER + 112 + 8;
    write(import_directory, &SECTION_ADDRESS.to_le_bytes());
    write(
        import_directory + 4,
        &IMPORT_DESCRIPTORS_BYTES.to_le_bytes(),
    );
    for (offset, value) in [
        (8, 0x200),
        (12, SECTION_ADDRESS),
        (16, 0x200),
        (20, SECTION as u32),
    ] {
        write(SECTION_HEADER + offset, &value.to_le_bytes());
    }
    let dll_name_address = SECTION_ADDRESS + IMPORT_DESCRIPTORS_BYTES;
    write(SECTION, &dll_name_address.to_le_bytes());
    write(SECTION + 12, &dll_name_address.to_le_bytes());
    write(SECTION + 16, &dll_name_address.to_le_bytes());
    write(SECTION + IMPORT_DESCRIPTORS_BYTES as usize, dll.as_bytes());
    program
}

fn a_folder_holding_a_module_wheel_linked_to(dll: &str) -> tempfile::TempDir {
    let wheels = tempfile::tempdir().unwrap();
    let wheel = std::fs::File::create(wheels.path().join("tatolab_opus.whl")).unwrap();
    let mut wheel = zip::ZipWriter::new(wheel);
    wheel
        .start_file(
            "tatolab/opus/_opus_native.pyd",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
    std::io::Write::write_all(&mut wheel, &an_extension_module_linked_to(dll)).unwrap();
    wheel.finish().unwrap();
    wheels
}

#[test]
fn a_module_wheel_needing_a_dll_nothing_supplies_is_refused_naming_both() {
    let wheels = a_folder_holding_a_module_wheel_linked_to("MSVCP140.dll");
    let refusal = run_over_module_wheels(wheels.path())
        .unwrap_err()
        .to_string();
    assert!(
        refusal.contains("tatolab_opus.whl/tatolab/opus/_opus_native.pyd needs msvcp140.dll"),
        "{refusal}"
    );
}

#[test]
fn a_module_wheel_needing_only_what_python_and_windows_supply_is_taken() {
    for dll in ["python3.dll", "KERNEL32.dll"] {
        let wheels = a_folder_holding_a_module_wheel_linked_to(dll);
        run_over_module_wheels(wheels.path()).unwrap();
    }
}

/// This test program is linked to Windows' own DLLs, as every Windows program is.
#[cfg(windows)]
#[test]
fn what_a_program_needs_is_read_from_the_program_itself() {
    let this_program = std::fs::read(std::env::current_exe().unwrap()).unwrap();
    assert!(
        dlls_a_program_needs(&this_program)
            .unwrap()
            .contains("kernel32.dll")
    );
}
