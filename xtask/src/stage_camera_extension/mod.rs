// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The macOS Camera Extension behind the virtual camera, compiled from
//! `runtime/tatolab-camera-extension` into the runtime unit's
//! `lib/tatolab/camera-extension/` beside the lend, signed ad hoc. The app
//! re-signs it with the Developer ID and moves it into its runtime helper.
//!
//! Its bundle version comes from its own sources, not the runtime's: macOS
//! replaces an activated extension whenever the version differs, and a
//! replaced extension does not start until the Mac restarts. So a release that
//! leaves the extension unchanged leaves its version unchanged too. A unit
//! built on Linux carries none.

use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};

use crate::build_runtime::{
    CAMERA_EXTENSION_BUNDLE_DIRECTORY_NAME, CAMERA_EXTENSION_BUNDLE_IDENTIFIER,
    camera_extension_directory_beside_the_lend, runtime_unit_lend_directory_in_the_workspace,
};
use sha2::{Digest, Sha256};

/// The extension's sources, relative to the workspace.
const CAMERA_EXTENSION_SOURCE_RELATIVE_TO_WORKSPACE: &str = "runtime/tatolab-camera-extension";

/// The placeholder `Info.plist` carries for the extension's version.
const CAMERA_EXTENSION_VERSION_PLACEHOLDER: &str = "@CAMERA_EXTENSION_VERSION@";

/// The frameworks the extension links.
const CAMERA_EXTENSION_FRAMEWORKS: [&str; 5] = [
    "CoreMediaIO",
    "CoreMedia",
    "CoreVideo",
    "VideoToolbox",
    "IOKit",
];

/// The extension's version, derived from the sources it is built from: it
/// changes exactly when `main.swift` or the `Info.plist` template does.
pub fn camera_extension_version_of(main_swift: &[u8], info_plist_template: &[u8]) -> String {
    let mut hasher = Sha256::new();
    for source in [main_swift, info_plist_template] {
        hasher.update((source.len() as u64).to_le_bytes());
        hasher.update(source);
    }
    let digest = hasher.finalize();
    let leading = u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]]);
    format!("1.0.{leading}")
}

/// `Info.plist` with the extension's version in place of its placeholder.
pub fn camera_extension_info_plist_for(
    info_plist_template: &str,
    camera_extension_version: &str,
) -> Result<String> {
    if !info_plist_template.contains(CAMERA_EXTENSION_VERSION_PLACEHOLDER) {
        bail!(
            "the Camera Extension's Info.plist carries no {CAMERA_EXTENSION_VERSION_PLACEHOLDER}"
        );
    }
    Ok(info_plist_template.replace(
        CAMERA_EXTENSION_VERSION_PLACEHOLDER,
        camera_extension_version,
    ))
}

/// The `swiftc` arguments that compile `main_swift` into `executable` for
/// macOS `deployment_target` on Apple Silicon.
pub fn camera_extension_swiftc_arguments(
    main_swift: &Path,
    executable: &Path,
    deployment_target: &str,
) -> Vec<String> {
    let mut arguments = vec![
        "swiftc".to_string(),
        "-O".to_string(),
        "-target".to_string(),
        format!("arm64-apple-macos{deployment_target}"),
        "-module-name".to_string(),
        "TatoStudioCamera".to_string(),
        "-o".to_string(),
        executable.display().to_string(),
        main_swift.display().to_string(),
    ];
    for framework in CAMERA_EXTENSION_FRAMEWORKS {
        arguments.push("-framework".to_string());
        arguments.push(framework.to_string());
    }
    arguments
}

/// The Camera Extension's directory in the runtime unit in `workspace_root`.
fn runtime_unit_camera_extension_directory_in_the_workspace(
    workspace_root: &Path,
) -> Result<PathBuf> {
    let lend_directory = runtime_unit_lend_directory_in_the_workspace(workspace_root);
    camera_extension_directory_beside_the_lend(&lend_directory).with_context(|| {
        format!(
            "the lend at {} has no directory beside it",
            lend_directory.display()
        )
    })
}

/// Build the Camera Extension into the runtime unit on macOS, for
/// `deployment_target`; `None` elsewhere.
pub fn stage_the_camera_extension(
    workspace_root: &Path,
    deployment_target: Option<&str>,
) -> Result<Option<PathBuf>> {
    let staged_directory =
        runtime_unit_camera_extension_directory_in_the_workspace(workspace_root)?;
    if staged_directory.exists() {
        std::fs::remove_dir_all(&staged_directory).with_context(|| {
            format!(
                "removing the Camera Extension an earlier build staged at {}",
                staged_directory.display()
            )
        })?;
    }
    let Some(deployment_target) = deployment_target else {
        return Ok(None);
    };
    let source = workspace_root.join(CAMERA_EXTENSION_SOURCE_RELATIVE_TO_WORKSPACE);
    let bundle = staged_directory.join(CAMERA_EXTENSION_BUNDLE_DIRECTORY_NAME);
    let macos_directory = bundle.join("Contents/MacOS");
    std::fs::create_dir_all(&macos_directory)
        .with_context(|| format!("creating {}", macos_directory.display()))?;

    let info_plist_template_path = source.join("Info.plist");
    let info_plist_template = std::fs::read_to_string(&info_plist_template_path)
        .with_context(|| format!("reading {}", info_plist_template_path.display()))?;
    let main_swift_path = source.join("main.swift");
    let main_swift = std::fs::read(&main_swift_path)
        .with_context(|| format!("reading {}", main_swift_path.display()))?;
    let info_plist = camera_extension_info_plist_for(
        &info_plist_template,
        &camera_extension_version_of(&main_swift, info_plist_template.as_bytes()),
    )?;
    let info_plist_path = bundle.join("Contents/Info.plist");
    std::fs::write(&info_plist_path, info_plist)
        .with_context(|| format!("writing {}", info_plist_path.display()))?;

    let executable = macos_directory.join(CAMERA_EXTENSION_BUNDLE_IDENTIFIER);
    let compiled = std::process::Command::new("xcrun")
        .args(camera_extension_swiftc_arguments(
            &main_swift_path,
            &executable,
            deployment_target,
        ))
        .status()
        .context("running `xcrun swiftc` for the Camera Extension")?;
    if !compiled.success() {
        bail!("compiling the Camera Extension failed with {compiled}");
    }
    let signed = std::process::Command::new("codesign")
        .args(["--force", "--sign", "-"])
        .arg(&bundle)
        .status()
        .context("signing the Camera Extension ad hoc")?;
    if !signed.success() {
        bail!("signing the Camera Extension ad hoc failed with {signed}");
    }
    tracing::info!(
        "stage-camera-extension: the Camera Extension is at {}",
        bundle.display()
    );
    Ok(Some(bundle))
}

#[cfg(test)]
mod tests;
