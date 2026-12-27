// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The host's programs a build step runs, found where a plain name would find
//! another program: on Windows `bash` names the Linux subsystem's and `tar` may
//! name Git's, which reads the `C:` of a path as a remote host.

#[cfg(windows)]
use anyhow::Context;
use anyhow::Result;
use std::process::Command;

/// `bash`, for the staging scripts under `scripts/`.
#[cfg(not(windows))]
pub(crate) fn bash_for_a_staging_script() -> Result<Command> {
    Ok(Command::new("bash"))
}

/// Git for Windows' own `bash`, for the staging scripts under `scripts/`.
#[cfg(windows)]
pub(crate) fn bash_for_a_staging_script() -> Result<Command> {
    let exec_path = standard_output_of(Command::new("git").arg("--exec-path"))
        .context("finding the bash Git for Windows installs")?;
    // `bin\bash.exe` puts Git's own tools on the script's PATH; the
    // `usr\bin\bash.exe` it starts does not.
    let bash = std::path::Path::new(exec_path.trim())
        .ancestors()
        .map(|directory| directory.join("bin").join("bash.exe"))
        .find(|bash| bash.is_file())
        .with_context(|| {
            format!(
                "no bin\\bash.exe above {}: a staging script needs the bash Git for Windows \
                 installs",
                exec_path.trim()
            )
        })?;
    Ok(Command::new(bash))
}

/// The Python that runs a staging script.
pub(crate) fn python_for_a_staging_script() -> Command {
    // Windows' own `python3` opens the Microsoft Store.
    Command::new(if cfg!(windows) { "python" } else { "python3" })
}

/// What `command` prints, refused with what it says on standard error where it fails.
#[cfg(windows)]
pub(crate) fn standard_output_of(command: &mut Command) -> Result<String> {
    let program = command.get_program().display().to_string();
    let output = command
        .output()
        .with_context(|| format!("running {program}"))?;
    anyhow::ensure!(
        output.status.success(),
        "{program} exited with {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    );
    String::from_utf8(output.stdout).with_context(|| format!("{program} answered no UTF-8"))
}

pub(crate) fn a_target_triple_is_windows(target_triple: &str) -> bool {
    target_triple.contains("-windows-")
}

/// The extension of the archive a program's release publishes for `target_triple`.
pub(crate) fn release_archive_extension_for(target_triple: &str) -> &'static str {
    if a_target_triple_is_windows(target_triple) {
        "zip"
    } else {
        "tar.gz"
    }
}

/// `tar`, which finds an archive's compression on its own.
#[cfg(not(windows))]
pub(crate) fn tar_reading_any_archive() -> Command {
    Command::new("tar")
}

/// Windows' own `tar`, which reads zip archives too.
#[cfg(windows)]
pub(crate) fn tar_reading_any_archive() -> Command {
    let windows_directory = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    Command::new(
        std::path::Path::new(&windows_directory)
            .join("System32")
            .join("tar.exe"),
    )
}
