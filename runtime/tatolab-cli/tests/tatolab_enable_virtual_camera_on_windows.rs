// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Where `tatolab enable-virtual-camera` finds the camera it installs, asked with `--print`, which
//! changes nothing on the machine: beside the command, wherever it was copied to.

#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use streamlib_windows_virtual_camera_contract::registration::{
    CAMERA_DLL_FILE_NAME, ProgramArchitecture,
};

/// A folder named as Tato Studio's installer names its own, with the command in its `bin`.
struct CommandCopiedOutOfItsUnit {
    _user: tempfile::TempDir,
    folder: PathBuf,
}

impl CommandCopiedOutOfItsUnit {
    fn new() -> Self {
        let user = tempfile::tempdir().unwrap();
        let folder = std::fs::canonicalize(user.path())
            .unwrap()
            .join("tato-studio");
        std::fs::create_dir_all(folder.join("bin")).unwrap();
        std::fs::copy(
            env!("CARGO_BIN_EXE_tatolab"),
            folder.join(r"bin\tatolab.exe"),
        )
        .unwrap();
        Self {
            _user: user,
            folder,
        }
    }

    fn dlls_folder(&self) -> PathBuf {
        self.folder.join(r"lib\tatolab\virtual-camera")
    }

    fn print_what_enabling_changes(&self) -> Output {
        Command::new(self.folder.join(r"bin\tatolab.exe"))
            .args(["enable-virtual-camera", "--print"])
            .output()
            .unwrap()
    }
}

/// `path` as a person reads it, without the `\\?\` before it.
fn as_a_person_reads_it(path: &Path) -> String {
    let path = path.display().to_string();
    path.strip_prefix(r"\\?\").unwrap_or(&path).to_owned()
}

#[test]
fn a_command_copied_out_of_its_unit_finds_the_camera_copied_beside_it() {
    let command = CommandCopiedOutOfItsUnit::new();
    for architecture in ProgramArchitecture::EVERY {
        let folder = command.dlls_folder().join(architecture.folder_name());
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(CAMERA_DLL_FILE_NAME), "a camera").unwrap();
    }

    let printed = command.print_what_enabling_changes();

    let words = String::from_utf8(printed.stdout).unwrap();
    assert!(printed.status.success(), "{words}");
    let from = format!("from {} into", as_a_person_reads_it(&command.dlls_folder()));
    assert!(words.contains(&from), "{from:?} is not in {words:?}");
    assert!(
        words.contains(r"%LOCALAPPDATA%\Tatolab\virtual-camera"),
        "{words}"
    );
}

#[test]
fn a_command_with_no_camera_beside_it_says_so_and_what_to_do() {
    let command = CommandCopiedOutOfItsUnit::new();

    let refused = command.print_what_enabling_changes();

    assert!(!refused.status.success());
    assert!(refused.stdout.is_empty());
    let words = String::from_utf8(refused.stderr).unwrap();
    let missing = as_a_person_reads_it(&command.dlls_folder());
    for expected in [
        "this tatolab carries no Tato Studio Camera to install",
        &missing,
        "Install Tato Studio or the Tatolab runtime again",
    ] {
        assert!(words.contains(expected), "{expected:?} is not in {words:?}");
    }
}
