// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Tato Studio Camera, whose DLLs the runtime unit carries, registered for the person running the
//! command. Nothing here needs an administrator.

use std::path::PathBuf;

use streamlib_runtime_client_contract::windows_virtual_camera_registration::{
    register_the_camera_for_this_user, unregister_the_camera_for_this_user,
};
use streamlib_windows_virtual_camera_contract::TATO_STUDIO_CAMERA_NAME;
use streamlib_windows_virtual_camera_contract::registration::{
    CAMERA_DLLS_FOLDER_IN_THE_RUNTIME_UNIT, keys_the_camera_is_registered_under,
};

use super::EnableVirtualCameraRequest;
use crate::TatolabCommandFailure;
use crate::verb_standard_output::write_verb_standard_output;

/// `tatolab enable-virtual-camera`, with `--print` or with `--remove`.
pub(crate) fn run_the_enable_virtual_camera_verb(
    request: EnableVirtualCameraRequest,
) -> Result<u8, TatolabCommandFailure> {
    let said = match request {
        EnableVirtualCameraRequest::PrintWithoutEnabling => what_enabling_changes(),
        EnableVirtualCameraRequest::Enable => {
            let installed_folder = register_the_camera_for_this_user(&carried_dlls_folder()?)
                .map_err(|refusal| TatolabCommandFailure::refused(refusal.to_string()))?;
            format!(
                "{TATO_STUDIO_CAMERA_NAME} is installed, from {}. A program that is already open \
                 lists it once it is started again.\n",
                installed_folder.display()
            )
        }
        EnableVirtualCameraRequest::Remove => {
            unregister_the_camera_for_this_user()
                .map_err(|refusal| TatolabCommandFailure::refused(refusal.to_string()))?;
            format!("{TATO_STUDIO_CAMERA_NAME} is removed.\n")
        }
    };
    write_verb_standard_output(&said)
}

/// The folder of the runtime unit this command sits in the `bin` of that carries the DLLs.
fn carried_dlls_folder() -> Result<PathBuf, TatolabCommandFailure> {
    let this_command = std::env::current_exe()
        .and_then(std::fs::canonicalize)
        .map_err(|failure| {
            TatolabCommandFailure::refused(format!(
                "cannot find where tatolab runs from: {failure}"
            ))
        })?;
    let runtime_unit = this_command
        .ancestors()
        .nth(2)
        .unwrap_or(this_command.as_path());
    Ok(runtime_unit.join(CAMERA_DLLS_FOLDER_IN_THE_RUNTIME_UNIT))
}

fn what_enabling_changes() -> String {
    let keys: String = keys_the_camera_is_registered_under()
        .iter()
        .map(|key| format!("  HKEY_CURRENT_USER\\{key}\n"))
        .collect();
    format!(
        "Copies {TATO_STUDIO_CAMERA_NAME}'s two DLLs into %LOCALAPPDATA%\\Tatolab\\virtual-camera \
         and writes these registry keys, each for 64-bit and for 32-bit programs:\n{keys}\
         `tatolab enable-virtual-camera --remove` undoes it.\n"
    )
}
