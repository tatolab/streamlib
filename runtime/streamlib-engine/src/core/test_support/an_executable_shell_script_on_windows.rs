// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A shell script Windows starts as a program: a copy of one small program,
//! which runs the script beside it through Git for Windows' shell.

use std::hash::{Hash as _, Hasher as _};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::core::runtime::a_temporary_directory_for_a_test::at_owner_only_mode;

const STAND_IN_PROGRAM_SOURCE: &str =
    include_str!("../../../tests/support/shell_script_stand_in_program.rs");

/// Write `script` so that starting `path` runs it.
pub(crate) fn write_an_executable_script(path: &Path, script: &str) {
    std::fs::copy(the_compiled_stand_in_program(), path).expect("the script's program is copied");
    let mut script_path = path.as_os_str().to_owned();
    script_path.push(".sh-script");
    std::fs::write(script_path, script).expect("the script is written");
}

/// The stand-in program, compiled once beside the test binaries.
fn the_compiled_stand_in_program() -> PathBuf {
    let folder = std::env::current_exe()
        .expect("the test binary's own path")
        .parent()
        .expect("the test binary's folder")
        .to_path_buf();
    let mut hash_of_the_source = std::hash::DefaultHasher::new();
    STAND_IN_PROGRAM_SOURCE.hash(&mut hash_of_the_source);
    let compiled = folder.join(format!(
        "shell-script-stand-in-{:016x}.exe",
        hash_of_the_source.finish()
    ));
    if compiled.is_file() {
        return compiled;
    }
    let compiled_by_this_process = at_owner_only_mode(
        tempfile::Builder::new()
            .prefix("shell-script-stand-in-")
            .tempdir_in(&folder)
            .expect("a folder to compile in"),
    )
    .expect("a folder to compile in");
    let source = compiled_by_this_process.path().join("stand_in.rs");
    std::fs::write(&source, STAND_IN_PROGRAM_SOURCE).expect("the source is written");
    let program = compiled_by_this_process.path().join("stand_in.exe");
    let output = Command::new("rustc")
        .args(["--edition", "2024", "-o"])
        .arg(&program)
        .arg(&source)
        .env("SHELL_THE_STAND_IN_RUNS", git_for_windows_shell())
        .output()
        .expect("rustc starts");
    assert!(
        output.status.success(),
        "the stand-in program does not compile: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    if let Err(refusal) = std::fs::rename(&program, &compiled) {
        assert!(
            compiled.is_file(),
            "the compiled stand-in program is not kept: {refusal}"
        );
    }
    compiled
}

fn git_for_windows_shell() -> PathBuf {
    let program_files = std::env::var_os("ProgramFiles").expect("Windows names its program folder");
    let shell = Path::new(&program_files).join(r"Git\usr\bin\sh.exe");
    assert!(
        shell.is_file(),
        "these tests run shell scripts through Git for Windows, which is not at {}",
        shell.display()
    );
    shell
}
