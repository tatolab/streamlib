// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Where Windows keeps what Tatolab stores for this user on this machine alone:
//! `%LOCALAPPDATA%\Tatolab`, which a roaming profile does not carry to another machine.

use std::ffi::OsString;
use std::path::PathBuf;

const LOCAL_APPLICATION_DATA_ENVIRONMENT_VARIABLE: &str = "LOCALAPPDATA";

const TATOLAB_FOLDER_INSIDE_LOCAL_APPLICATION_DATA: &str = "Tatolab";

/// Why `%LOCALAPPDATA%` names no place for this user's files.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LocalApplicationDataFolderRefusal {
    /// The variable is unset or empty.
    #[error("{LOCAL_APPLICATION_DATA_ENVIRONMENT_VARIABLE} is not set")]
    IsNotSet,
    /// The variable names a relative path.
    #[error(
        "{LOCAL_APPLICATION_DATA_ENVIRONMENT_VARIABLE} is {value:?}, which is not an absolute path"
    )]
    IsNotAnAbsolutePath { value: OsString },
}

/// `%LOCALAPPDATA%\Tatolab`, from the process environment.
pub(crate) fn this_users_local_tatolab_folder() -> Result<PathBuf, LocalApplicationDataFolderRefusal>
{
    local_tatolab_folder_from(std::env::var_os(
        LOCAL_APPLICATION_DATA_ENVIRONMENT_VARIABLE,
    ))
}

fn local_tatolab_folder_from(
    local_application_data: Option<OsString>,
) -> Result<PathBuf, LocalApplicationDataFolderRefusal> {
    let value = local_application_data
        .filter(|value| !value.is_empty())
        .ok_or(LocalApplicationDataFolderRefusal::IsNotSet)?;
    let local_application_data_folder = PathBuf::from(&value);
    if !local_application_data_folder.is_absolute() {
        return Err(LocalApplicationDataFolderRefusal::IsNotAnAbsolutePath { value });
    }
    Ok(local_application_data_folder.join(TATOLAB_FOLDER_INSIDE_LOCAL_APPLICATION_DATA))
}

#[cfg(test)]
mod tests;
