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
