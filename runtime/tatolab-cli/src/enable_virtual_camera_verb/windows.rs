// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Tato Studio Camera, whose DLLs the runtime unit carries, registered for the person running the
//! command. Nothing here needs an administrator.

use std::path::{Path, PathBuf};

use streamlib_runtime_client_contract::resolved_path::resolve_every_link_in;
use streamlib_runtime_client_contract::windows_virtual_camera_registration::{
    INSTALLED_CAMERAS_FOLDER_NAME, register_the_camera_for_this_user,
    unregister_the_camera_for_this_user,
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
        EnableVirtualCameraRequest::PrintWithoutEnabling => {
            what_enabling_changes(&carried_dlls_folder()?)
        }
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
            let folders_left = unregister_the_camera_for_this_user()
                .map_err(|refusal| TatolabCommandFailure::refused(refusal.to_string()))?;
            what_was_removed(&folders_left)
        }
    };
    write_verb_standard_output(&said)
}

/// The folder that carries the DLLs in the runtime unit this command sits in the `bin` of. Tato
/// Studio's installer lays the two out the same way around the command it copies out of its unit.
fn carried_dlls_folder() -> Result<PathBuf, TatolabCommandFailure> {
    let this_command = std::env::current_exe()
        .and_then(resolve_every_link_in)
        .map_err(|failure| {
            TatolabCommandFailure::refused(format!(
                "cannot find where tatolab runs from: {failure}"
            ))
        })?;
    let nothing_to_install = |why: String| {
        TatolabCommandFailure::refused(format!(
            "this tatolab carries no {TATO_STUDIO_CAMERA_NAME} to install: {why}. Install Tato \
             Studio or the Tatolab runtime again, then run this again"
        ))
    };
    let Some(runtime_unit) = this_command.parent().and_then(Path::parent) else {
        return Err(nothing_to_install(format!(
            "{} is in no folder of a runtime",
            this_command.display()
        )));
    };
    let carried_dlls_folder =
        runtime_unit.join(CAMERA_DLLS_FOLDER_IN_THE_RUNTIME_UNIT.replace('/', r"\"));
    if carried_dlls_folder.is_dir() {
        Ok(carried_dlls_folder)
    } else {
        Err(nothing_to_install(format!(
            "there is no {}",
            carried_dlls_folder.display()
        )))
    }
}

fn what_enabling_changes(carried_dlls_folder: &Path) -> String {
    let keys: String = keys_the_camera_is_registered_under()
        .iter()
        .map(|key| format!("  HKEY_CURRENT_USER\\{key}\n"))
        .collect();
    format!(
        "Copies {TATO_STUDIO_CAMERA_NAME}'s two DLLs from {} into \
         %LOCALAPPDATA%\\Tatolab\\{INSTALLED_CAMERAS_FOLDER_NAME} and writes these registry keys, \
         each for 64-bit and for 32-bit programs:\n{keys}\
         `tatolab enable-virtual-camera --remove` undoes it.\n",
        carried_dlls_folder.display()
    )
}

fn what_was_removed(folders_left: &[PathBuf]) -> String {
    if folders_left.is_empty() {
        return format!("{TATO_STUDIO_CAMERA_NAME} is removed.\n");
    }
    let folders: String = folders_left
        .iter()
        .map(|folder| format!("  {}\n", folder.display()))
        .collect();
    format!(
        "{TATO_STUDIO_CAMERA_NAME} is no longer listed, but a program that showed it still has its \
         files open, in:\n{folders}Close that program, then run `tatolab enable-virtual-camera \
         --remove` again to remove them.\n"
    )
}
