// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Perfetto's `trace_processor_shell`, the program the runtime answers questions of a performance
//! recording with. Perfetto's release archive for the host's target, at one pinned version, is
//! checked against its pinned sha256 and kept under `target/`, so a second run whose archive still
//! matches downloads nothing. `build-runtime` places the program in the unit's `bin/` beside
//! `tatolabd`, and the engine's test reads a recording back with it.

use crate::build_runtime::RUNTIME_UNIT_TRACE_PROCESSOR_EXECUTABLE_FILE_NAME;
use crate::directories_the_build_writes::replace_with_an_empty_directory;
use crate::stage_runtime_unit_carried_packages::the_kept_download_pinned_by;
use anyhow::{Context, Result, bail};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// The Perfetto version whose trace processor the runtime unit carries.
pub const PINNED_PERFETTO_VERSION: &str = "60.0";

/// Where the unpacked program is kept, relative to the workspace.
const TRACE_PROCESSOR_STAGING_DIRECTORY_RELATIVE_TO_WORKSPACE: &str =
    "target/runtime-unit-trace-processor";

/// One target's archive of Perfetto's release and the sha256 it is checked against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PinnedPerfettoArchive {
    /// What Perfetto calls the target, in its archive's name and as the folder inside it.
    pub perfetto_target: &'static str,
    /// The archive's sha256.
    pub sha256_hex: &'static str,
}

/// Linux's archive.
pub const PINNED_PERFETTO_ARCHIVE_FOR_LINUX_X86_64: PinnedPerfettoArchive = PinnedPerfettoArchive {
    perfetto_target: "linux-amd64",
    sha256_hex: "62c848fba22e66fb870e2832f697ba0a6a7ce91305b2b16454dadf20051d8e10",
};

/// macOS's archive, for Apple silicon.
pub const PINNED_PERFETTO_ARCHIVE_FOR_MACOS_AARCH64: PinnedPerfettoArchive =
    PinnedPerfettoArchive {
        perfetto_target: "mac-arm64",
        sha256_hex: "324749f05870d15ee72eb7edc14cfba9cc5c329ba365809a4c33f886543434f3",
    };

/// Windows' archive.
pub const PINNED_PERFETTO_ARCHIVE_FOR_WINDOWS_X86_64: PinnedPerfettoArchive =
    PinnedPerfettoArchive {
        perfetto_target: "windows-amd64",
        sha256_hex: "4c9d4e3180da2c6306d4e877ae55ff03877289724ba2f7bb0e87d07a74a8f177",
    };

impl PinnedPerfettoArchive {
    /// The archive's download URL on Perfetto's GitHub release.
    pub fn url(&self) -> String {
        format!(
            "https://github.com/google/perfetto/releases/download/v{PINNED_PERFETTO_VERSION}/{}.zip",
            self.perfetto_target
        )
    }
}

/// The archive for the target this xtask runs on, which is the target `build-runtime` builds the
/// runtime unit for.
pub fn pinned_perfetto_archive_for_this_host() -> Result<PinnedPerfettoArchive> {
    if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Ok(PINNED_PERFETTO_ARCHIVE_FOR_LINUX_X86_64)
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        Ok(PINNED_PERFETTO_ARCHIVE_FOR_MACOS_AARCH64)
    } else if cfg!(all(windows, target_arch = "x86_64")) {
        Ok(PINNED_PERFETTO_ARCHIVE_FOR_WINDOWS_X86_64)
    } else {
        bail!(
            "the runtime unit carries Perfetto's trace processor for x86_64 Linux, x86_64 \
             Windows and Apple-silicon macOS only; this host is none of them"
        )
    }
}

/// Download the host's pinned archive unless the kept one already matches its sha256, unpack the
/// trace processor from it, and return where it is.
pub fn stage_the_runtime_unit_trace_processor(workspace_root: &Path) -> Result<PathBuf> {
    let pinned_archive = pinned_perfetto_archive_for_this_host()?;
    let archive = the_kept_download_pinned_by(
        workspace_root,
        &pinned_archive.url(),
        pinned_archive.sha256_hex,
        OsStr::new(&format!(
            "perfetto-{PINNED_PERFETTO_VERSION}-{}.zip",
            pinned_archive.perfetto_target
        )),
    )?;
    let trace_processor = unpack_the_trace_processor(
        &archive,
        pinned_archive.perfetto_target,
        &workspace_root
            .join(TRACE_PROCESSOR_STAGING_DIRECTORY_RELATIVE_TO_WORKSPACE)
            .join(pinned_archive.perfetto_target),
    )?;
    tracing::info!(
        "stage-runtime-unit-trace-processor: Perfetto {PINNED_PERFETTO_VERSION}'s is at {}",
        trace_processor.display()
    );
    Ok(trace_processor)
}

/// Unpack the trace processor from Perfetto's `archive` for `perfetto_target` into
/// `unpacked_directory`, emptied first, and return it.
pub fn unpack_the_trace_processor(
    archive: &Path,
    perfetto_target: &str,
    unpacked_directory: &Path,
) -> Result<PathBuf> {
    let path_in_the_archive =
        format!("{perfetto_target}/{RUNTIME_UNIT_TRACE_PROCESSOR_EXECUTABLE_FILE_NAME}");
    let mut opened_archive = zip::ZipArchive::new(
        std::fs::File::open(archive).with_context(|| format!("opening {}", archive.display()))?,
    )
    .with_context(|| format!("reading {} as a zip", archive.display()))?;
    let mut packed = opened_archive
        .by_name(&path_in_the_archive)
        .with_context(|| format!("{} holds no {path_in_the_archive}", archive.display()))?;
    replace_with_an_empty_directory(unpacked_directory)?;
    let trace_processor =
        unpacked_directory.join(RUNTIME_UNIT_TRACE_PROCESSOR_EXECUTABLE_FILE_NAME);
    let mut unpacked = std::fs::File::create(&trace_processor)
        .with_context(|| format!("creating {}", trace_processor.display()))?;
    std::io::copy(&mut packed, &mut unpacked)
        .with_context(|| format!("unpacking {path_in_the_archive}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        unpacked
            .set_permissions(std::fs::Permissions::from_mode(0o755))
            .with_context(|| format!("making {} a program", trace_processor.display()))?;
    }
    Ok(trace_processor)
}

#[cfg(test)]
mod tests;
