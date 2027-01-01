// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Stages the Visual C++ runtime DLLs of the Visual Studio that builds the unit into the wheel's
//! package tree, from where a node interpreter's extension modules load them: the carried
//! CPython has `vcruntime140.dll` alone, and numba and OpenColorIO also need `msvcp140.dll`.

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

use crate::build_runtime::BUNDLED_VISUAL_CPP_RUNTIME_DIRECTORY_NAME;
use crate::directories_the_build_writes::{
    RUNTIME_PACKAGE_OF_THE_WHEEL_RELATIVE_TO_WORKSPACE, replace_with_an_empty_directory,
};
use crate::programs_the_build_runs::standard_output_of;

/// The DLLs of the C++ runtime, and of the OpenMP one numba's thread pool may use, as
/// `vswhere -find` matches them below a Visual Studio installation.
const REDISTRIBUTABLE_DLL_PATTERNS: [&str; 2] = [
    "VC\\Redist\\MSVC\\*\\x64\\Microsoft.VC*.CRT\\*.dll",
    "VC\\Redist\\MSVC\\*\\x64\\Microsoft.VC*.OpenMP\\vcomp140.dll",
];

/// Replace the wheel's Visual C++ runtime directory with this machine's Visual Studio's DLLs.
pub fn stage_the_windows_visual_cpp_runtime(workspace_root: &Path) -> Result<()> {
    let runtime_directory = workspace_root
        .join(RUNTIME_PACKAGE_OF_THE_WHEEL_RELATIVE_TO_WORKSPACE)
        .join(BUNDLED_VISUAL_CPP_RUNTIME_DIRECTORY_NAME);
    replace_with_an_empty_directory(&runtime_directory)?;
    for pattern in REDISTRIBUTABLE_DLL_PATTERNS {
        for dll in the_newest_redistributable_dlls_matching(pattern)? {
            let file_name = dll
                .file_name()
                .with_context(|| format!("{} names no file", dll.display()))?;
            std::fs::copy(&dll, runtime_directory.join(file_name))
                .with_context(|| format!("copying {}", dll.display()))?;
        }
    }
    Ok(())
}

/// The DLLs matching `pattern` in the one newest redistributable folder that holds any.
fn the_newest_redistributable_dlls_matching(pattern: &str) -> Result<Vec<PathBuf>> {
    let program_files = std::env::var_os("ProgramFiles(x86)")
        .context("ProgramFiles(x86) is unset, so Visual Studio's vswhere cannot be found")?;
    let vswhere = Path::new(&program_files).join("Microsoft Visual Studio\\Installer\\vswhere.exe");
    let found = standard_output_of(std::process::Command::new(&vswhere).args([
        "-latest",
        "-products",
        "*",
        "-utf8",
        "-find",
        pattern,
    ]))?;
    let dlls: Vec<PathBuf> = found.lines().map(PathBuf::from).collect();
    let newest_folder = dlls
        .iter()
        .filter_map(|dll| dll.parent())
        .max_by_key(|folder| the_redistributable_version_in(folder))
        .with_context(|| {
            format!(
                "Visual Studio holds no {pattern}: install its \"C++ Redistributable Update\" \
                 component"
            )
        })?
        .to_path_buf();
    Ok(dlls
        .into_iter()
        .filter(|dll| dll.parent() == Some(&newest_folder))
        .collect())
}

/// The numbers of the version folder in `folder`, `14.44.35112`, empty with none.
fn the_redistributable_version_in(folder: &Path) -> Vec<u32> {
    folder
        .iter()
        .filter_map(|part| part.to_str())
        .find_map(|part| {
            part.split('.')
                .map(|number| number.parse().ok())
                .collect::<Option<Vec<u32>>>()
                .filter(|numbers| numbers.len() > 1)
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;
