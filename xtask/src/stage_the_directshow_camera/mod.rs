// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The Windows virtual camera's DLLs, built from `runtime/tatolab-directshow-camera` into the
//! runtime unit's `lib/tatolab/virtual-camera/`: one for 64-bit programs and one for 32-bit ones,
//! as each loads into the program that opens the camera. `tatolab enable-virtual-camera` installs
//! them from there.

use anyhow::{Context, Result, ensure};
use object::pe::{ImageNtHeaders32, ImageNtHeaders64};
use object::read::pe::{ExportTable, ImageNtHeaders, PeFile};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use streamlib_windows_virtual_camera_contract::registration::{
    CAMERA_DLL_FILE_NAME, CAMERA_DLLS_FOLDER_IN_THE_RUNTIME_UNIT, ProgramArchitecture,
};

use crate::directories_the_build_writes::replace_with_an_empty_directory;

const DIRECTSHOW_CAMERA_PACKAGE: &str = "tatolab-directshow-camera";

/// What COM finds in a DLL by name. A 32-bit DLL's own convention decorates them, which COM does
/// not look for.
const EXPORTS_COM_LOOKS_FOR: [&str; 2] = ["DllCanUnloadNow", "DllGetClassObject"];

fn target_triple_of(architecture: ProgramArchitecture) -> &'static str {
    match architecture {
        ProgramArchitecture::X64 => "x86_64-pc-windows-msvc",
        ProgramArchitecture::X86 => "i686-pc-windows-msvc",
    }
}

/// Build both DLLs into the runtime unit at `runtime_unit_root`, optimized whatever the unit's
/// profile, as they run inside other people's programs.
pub fn stage_the_directshow_camera(workspace_root: &Path, runtime_unit_root: &Path) -> Result<()> {
    let staged_folder = runtime_unit_root.join(CAMERA_DLLS_FOLDER_IN_THE_RUNTIME_UNIT);
    replace_with_an_empty_directory(&staged_folder)?;
    for architecture in ProgramArchitecture::EVERY {
        let target_triple = target_triple_of(architecture);
        run_to_success(
            std::process::Command::new("rustup")
                .args(["target", "add", target_triple])
                .current_dir(workspace_root),
        )?;
        let built = build_the_dll_for(workspace_root, target_triple)?;
        let contents =
            std::fs::read(&built).with_context(|| format!("reading {}", built.display()))?;
        refuse_a_dll_com_finds_nothing_in(&contents, architecture)
            .with_context(|| format!("checking {}", built.display()))?;
        let folder = staged_folder.join(architecture.folder_name());
        std::fs::create_dir_all(&folder)
            .with_context(|| format!("creating {}", folder.display()))?;
        let staged = folder.join(CAMERA_DLL_FILE_NAME);
        std::fs::write(&staged, &contents)
            .with_context(|| format!("writing {}", staged.display()))?;
        tracing::info!(
            "stage-directshow-camera: {} KB at {}",
            contents.len() / 1024,
            staged.display()
        );
    }
    Ok(())
}

fn build_the_dll_for(workspace_root: &Path, target_triple: &str) -> Result<PathBuf> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let built = run_to_success(
        std::process::Command::new(cargo)
            .args(["build", "--message-format=json-render-diagnostics"])
            .args(["--release", "--lib", "-p", DIRECTSHOW_CAMERA_PACKAGE])
            .args(["--target", target_triple])
            .current_dir(workspace_root),
    )?;
    the_dll_cargo_built(&built)
}

/// What `command` wrote to its standard output, refused where it fails.
fn run_to_success(command: &mut std::process::Command) -> Result<String> {
    let output = command
        .stderr(std::process::Stdio::inherit())
        .output()
        .with_context(|| format!("running {command:?}"))?;
    ensure!(
        output.status.success(),
        "{command:?} failed with {}",
        output.status
    );
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The camera's DLL among what the JSON messages of `cargo build` name.
fn the_dll_cargo_built(cargo_build_messages: &str) -> Result<PathBuf> {
    cargo_build_messages
        .lines()
        .filter_map(|message| serde_json::from_str::<serde_json::Value>(message).ok())
        .filter(|message| message["reason"] == "compiler-artifact")
        .filter_map(|message| message["filenames"].as_array().cloned())
        .flatten()
        .filter_map(|file| file.as_str().map(PathBuf::from))
        .find(|file| {
            file.file_name()
                .is_some_and(|file_name| file_name == CAMERA_DLL_FILE_NAME)
        })
        .with_context(|| format!("`cargo build` named no {CAMERA_DLL_FILE_NAME}"))
}

/// Refuse a DLL that `architecture`'s programs cannot load, or in which COM finds no camera.
fn refuse_a_dll_com_finds_nothing_in(
    contents: &[u8],
    architecture: ProgramArchitecture,
) -> Result<()> {
    let exports = match architecture {
        ProgramArchitecture::X64 => exports_of::<ImageNtHeaders64>(contents),
        ProgramArchitecture::X86 => exports_of::<ImageNtHeaders32>(contents),
    }
    .with_context(|| {
        format!(
            "this is no DLL {} programs load",
            architecture.folder_name()
        )
    })?;
    for looked_for in EXPORTS_COM_LOOKS_FOR {
        ensure!(
            exports.contains(looked_for),
            "it exports no {looked_for}, but {exports:?}"
        );
    }
    Ok(())
}

fn exports_of<Headers: ImageNtHeaders>(contents: &[u8]) -> Result<BTreeSet<String>> {
    let dll = PeFile::<Headers>::parse(contents)?;
    let exports: ExportTable<'_> = dll
        .data_directories()
        .export_table(contents, &dll.section_table())?
        .context("it exports nothing")?;
    exports
        .name_iter()
        .map(|(name_address, _)| {
            let name = exports.name_from_pointer(name_address)?;
            Ok(String::from_utf8_lossy(name).into_owned())
        })
        .collect()
}

#[cfg(test)]
mod tests;
