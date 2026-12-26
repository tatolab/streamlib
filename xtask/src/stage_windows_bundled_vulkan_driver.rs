// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Stages the Vulkan loader and lavapipe into the Windows wheel's package tree, so a machine
//! with no GPU driver still has a Vulkan device: `vulkan-1.dll`, `vulkan_lvp.dll` and
//! `lvp_icd.x86_64.json` in `sdk/streamlib-python-wheel/python/tatolab/runtime/_vulkan_driver/`.
//!
//! The loader is built from Khronos' sources at the tag the macOS and Linux units build theirs
//! from, and is kept under `target/`. Its own build links the C runtime statically. lavapipe
//! comes from the mesa-dist-win release of the Mesa version the Linux unit builds.

use anyhow::{Context, Result, ensure};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::build_runtime::{
    BUNDLED_ICD_MANIFEST_FILE_NAME, BUNDLED_VULKAN_DRIVER_DIRECTORY_NAME,
    BUNDLED_VULKAN_DRIVER_LIBRARY_FILE_NAME, VERSIONED_VULKAN_LOADER_LIBRARY_FILE_NAME,
};
use crate::directories_the_build_writes::{
    RUNTIME_PACKAGE_OF_THE_WHEEL_RELATIVE_TO_WORKSPACE, replace_with_an_empty_directory,
};
use crate::programs_the_build_runs::standard_output_of;
use crate::stage_runtime_unit_carried_packages::the_kept_download_pinned_by;

const VULKAN_LOADER_TAG: &str = "vulkan-sdk-1.4.357.0";
const VULKAN_LOADER_COMMIT: &str = "5f157b62e333c63260d05d81bf66faa216ab0fb8";
const VULKAN_HEADERS_COMMIT: &str = "e3b1eec08173d6b825cd3ac88c885a63b621504a";

/// The one CMake pin the loader is built with, as `uvx` resolves it. It must know the newest Visual
/// Studio of the machines that build the unit, or it generates for `nmake`, which takes no `-A`.
const PINNED_CMAKE_REQUIREMENT_FOR_UVX: &str = "cmake@4.5.1";

const MESA_RELEASE_ARCHIVE_URL: &str = "https://github.com/pal1000/mesa-dist-win/releases/download/26.2.4/mesa3d-26.2.4-release-msvc.7z";
const MESA_RELEASE_ARCHIVE_SHA256_HEX: &str =
    "351fc8c8b695878ffb3eaa044b3ead08672a48b1a045e3c3e3975811df0f6695";

/// The folder of the Mesa release holding its 64-bit files.
const MESA_RELEASE_64_BIT_DIRECTORY: &str = "x64";

/// Where the loader's sources, build and result are kept, relative to the workspace.
const VULKAN_LOADER_BUILD_DIRECTORY_RELATIVE_TO_WORKSPACE: &str = "target/windows-vulkan-loader";

/// Replace the wheel's bundled Vulkan driver directory with the loader, lavapipe and its manifest.
pub fn stage_the_windows_bundled_vulkan_driver(workspace_root: &Path) -> Result<()> {
    let loader = the_vulkan_loader_built_from_source(workspace_root)?;
    let mesa_release_archive = the_kept_download_pinned_by(
        workspace_root,
        MESA_RELEASE_ARCHIVE_URL,
        MESA_RELEASE_ARCHIVE_SHA256_HEX,
        OsStr::new("mesa3d-release-msvc.7z"),
    )?;

    let driver_directory = workspace_root
        .join(RUNTIME_PACKAGE_OF_THE_WHEEL_RELATIVE_TO_WORKSPACE)
        .join(BUNDLED_VULKAN_DRIVER_DIRECTORY_NAME);
    replace_with_an_empty_directory(&driver_directory)?;
    let staged_loader = driver_directory.join(VERSIONED_VULKAN_LOADER_LIBRARY_FILE_NAME);
    std::fs::copy(&loader, &staged_loader).with_context(|| {
        format!(
            "copying {} to {}",
            loader.display(),
            staged_loader.display()
        )
    })?;

    let mut mesa_release =
        sevenz_rust2::ArchiveReader::open(&mesa_release_archive, sevenz_rust2::Password::empty())
            .with_context(|| format!("reading {}", mesa_release_archive.display()))?;
    // The manifest names the library beside it, so it travels unedited.
    for file_name in [
        BUNDLED_VULKAN_DRIVER_LIBRARY_FILE_NAME,
        BUNDLED_ICD_MANIFEST_FILE_NAME,
    ] {
        let path_in_the_archive = format!("{MESA_RELEASE_64_BIT_DIRECTORY}/{file_name}");
        let contents = mesa_release
            .read_file(&path_in_the_archive)
            .with_context(|| {
                format!(
                    "unpacking {path_in_the_archive} from {}",
                    mesa_release_archive.display()
                )
            })?;
        let staged_file = driver_directory.join(file_name);
        std::fs::write(&staged_file, contents)
            .with_context(|| format!("writing {}", staged_file.display()))?;
    }
    tracing::info!(
        "build-runtime: the Vulkan loader {VULKAN_LOADER_TAG} and lavapipe are staged in {}",
        driver_directory.display()
    );
    Ok(())
}

/// The loader built at [`VULKAN_LOADER_COMMIT`], built now when no kept one is there.
fn the_vulkan_loader_built_from_source(workspace_root: &Path) -> Result<PathBuf> {
    let build_directory = workspace_root
        .join(VULKAN_LOADER_BUILD_DIRECTORY_RELATIVE_TO_WORKSPACE)
        .join(the_kept_loaders_directory_name());
    let kept_loader = build_directory.join(VERSIONED_VULKAN_LOADER_LIBRARY_FILE_NAME);
    if kept_loader.is_file() {
        return Ok(kept_loader);
    }
    replace_with_an_empty_directory(&build_directory)?;

    let headers_sources = build_directory.join("headers");
    let loader_sources = build_directory.join("loader");
    clone_a_khronos_repository("Vulkan-Headers", VULKAN_HEADERS_COMMIT, &headers_sources)?;
    clone_a_khronos_repository("Vulkan-Loader", VULKAN_LOADER_COMMIT, &loader_sources)?;

    let installed_headers = build_directory.join("installed-headers");
    let headers_build = build_directory.join("headers-build");
    let loader_build = build_directory.join("loader-build");
    run_the_build_step(
        cmake()
            .arg("-S")
            .arg(&headers_sources)
            .arg("-B")
            .arg(&headers_build)
            .args(["-A", "x64"]),
    )?;
    run_the_build_step(
        cmake()
            .arg("--install")
            .arg(&headers_build)
            .arg("--prefix")
            .arg(&installed_headers),
    )?;
    run_the_build_step(
        cmake()
            .arg("-S")
            .arg(&loader_sources)
            .arg("-B")
            .arg(&loader_build)
            .args(["-A", "x64", "-D", "BUILD_TESTS=OFF", "-D"])
            .arg(format!("CMAKE_PREFIX_PATH={}", installed_headers.display())),
    )?;
    run_the_build_step(
        cmake()
            .arg("--build")
            .arg(&loader_build)
            .args(["--config", "Release", "--target", "vulkan"]),
    )?;

    let built_loader = loader_build
        .join("loader")
        .join("Release")
        .join(VERSIONED_VULKAN_LOADER_LIBRARY_FILE_NAME);
    // Moved, not copied, so a loader that is there is a whole one.
    std::fs::rename(&built_loader, &kept_loader).with_context(|| {
        format!(
            "moving {} to {}",
            built_loader.display(),
            kept_loader.display()
        )
    })?;
    Ok(kept_loader)
}

/// The folder of the loader built from the pinned commits, named by the start of each: the Visual
/// Studio build writes far below it, and takes no path past 260 characters.
fn the_kept_loaders_directory_name() -> String {
    const CHARACTERS_OF_EACH_COMMIT: usize = 8;
    format!(
        "{}-{}",
        &VULKAN_LOADER_COMMIT[..CHARACTERS_OF_EACH_COMMIT],
        &VULKAN_HEADERS_COMMIT[..CHARACTERS_OF_EACH_COMMIT]
    )
}

fn cmake() -> Command {
    let mut cmake = Command::new("uvx");
    cmake.arg(PINNED_CMAKE_REQUIREMENT_FOR_UVX);
    cmake
}

/// Clone `repository` at [`VULKAN_LOADER_TAG`] into `sources`, refused where the tag no longer
/// names `commit`. The loader's own test data has file names Git for Windows writes only when told
/// to pass 260 characters.
fn clone_a_khronos_repository(repository: &str, commit: &str, sources: &Path) -> Result<()> {
    run_the_build_step(
        Command::new("git")
            .args(["-c", "advice.detachedHead=false"])
            .args(["-c", "core.longpaths=true"])
            .args(["clone", "--quiet"])
            .args(["--depth", "1", "--branch", VULKAN_LOADER_TAG])
            .arg(format!("https://github.com/KhronosGroup/{repository}"))
            .arg(sources),
    )?;
    let head = standard_output_of(
        Command::new("git")
            .arg("-C")
            .arg(sources)
            .args(["rev-parse", "HEAD"]),
    )?;
    let head = head.trim();
    ensure!(
        head == commit,
        "{repository}'s tag {VULKAN_LOADER_TAG} names {head}, not the pinned {commit}"
    );
    Ok(())
}

fn run_the_build_step(step: &mut Command) -> Result<()> {
    let status = step
        .status()
        .with_context(|| format!("running {}", step.get_program().display()))?;
    ensure!(
        status.success(),
        "{} {} exited with {status}",
        step.get_program().display(),
        step.get_args()
            .map(|argument| argument.to_string_lossy())
            .collect::<Vec<_>>()
            .join(" ")
    );
    Ok(())
}
