// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Tato Studio Camera listed among this user's cameras, and taken off the list, no administrator
//! asked.
//!
//! The DLLs are copied out of the runtime unit into a folder named for their contents, so a unit
//! that updates never writes over a DLL that a program showing the camera has loaded.

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

use streamlib_windows_virtual_camera_contract::registration::{
    CAMERA_DLL_FILE_NAME, ProgramArchitecture, RegistryData, camera_dll_path_key,
    entries_registering, keys_shared_with_other_cameras, keys_the_camera_is_registered_under,
};
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_ALL_ACCESS, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY, KEY_WRITE,
    REG_BINARY, REG_OPTION_NON_VOLATILE, REG_SAM_FLAGS, REG_SZ, RRF_RT_REG_SZ, RegCloseKey,
    RegCreateKeyExW, RegDeleteKeyExW, RegDeleteTreeW, RegGetValueW, RegOpenKeyExW,
    RegQueryInfoKeyW, RegSetValueExW,
};

use crate::fnv1a_64::fnv1a_64;
use crate::once_no_program_holds_it::{
    remove_a_folder_once_no_program_holds_it, remove_an_empty_folder_once_no_program_holds_it,
};
use crate::owner_only_directory::create_an_owner_only_directory_and_its_missing_parents;
use crate::owner_only_file_written_whole::write_an_owner_only_file_whole;
use crate::windows_local_application_data_folder::{
    LocalApplicationDataFolderRefusal, this_users_local_tatolab_folder,
};
use crate::windows_user::nul_terminated_utf16;

/// The folder inside `%LOCALAPPDATA%\Tatolab` that holds one folder per version of the DLLs.
pub const INSTALLED_CAMERAS_FOLDER_NAME: &str = "virtual-camera";

/// Why the camera was not listed, or not taken off the list.
#[derive(Debug, thiserror::Error)]
pub enum VirtualCameraRegistrationRefusal {
    #[error("this runtime carries no camera to install: {path} cannot be read: {error}")]
    CarriedDllNotRead { path: PathBuf, error: io::Error },
    #[error(transparent)]
    NoLocalFolder(#[from] LocalApplicationDataFolderRefusal),
    #[error("the camera cannot be written to {path}: {error}")]
    DllNotInstalled { path: PathBuf, error: io::Error },
    #[error("the camera cannot be listed from {path:?}, which is not written in Unicode")]
    DllPathNotUnicode { path: PathBuf },
    #[error(r"the registry refused a change to HKEY_CURRENT_USER\{key}: {error}")]
    RegistryRefused { key: String, error: io::Error },
    #[error(
        "Windows gives {architecture} programs the camera built for others: its registry does not \
         keep them apart"
    )]
    ArchitecturesNotKeptApart { architecture: &'static str },
}

/// The registry one architecture's programs read.
struct RegistryOfOneArchitecture {
    architecture: ProgramArchitecture,
    /// What stands for `HKEY_CURRENT_USER`.
    this_users_root: HKEY,
    view: REG_SAM_FLAGS,
}

fn every_architectures_registry() -> [RegistryOfOneArchitecture; 2] {
    ProgramArchitecture::EVERY.map(|architecture| RegistryOfOneArchitecture {
        architecture,
        this_users_root: HKEY_CURRENT_USER,
        view: match architecture {
            ProgramArchitecture::X64 => KEY_WOW64_64KEY,
            ProgramArchitecture::X86 => KEY_WOW64_32KEY,
        },
    })
}

impl RegistryOfOneArchitecture {
    /// The path the camera's DLL is registered under, or `None` where it is not.
    fn registered_dll_path(&self) -> io::Result<Option<PathBuf>> {
        let Some(key) = self.open_key(&camera_dll_path_key(), KEY_READ)? else {
            return Ok(None);
        };
        default_text_of(&key).map(|path| path.map(PathBuf::from))
    }

    fn open_key(&self, key: &str, access: REG_SAM_FLAGS) -> io::Result<Option<OpenRegistryKey>> {
        let key = nul_terminated_utf16(OsStr::new(key));
        let mut opened = std::ptr::null_mut();
        // SAFETY: the key is nul-terminated, and `opened` receives a key taken over below.
        let status = unsafe {
            RegOpenKeyExW(
                self.this_users_root,
                key.as_ptr(),
                0,
                access | self.view,
                &mut opened,
            )
        };
        match status {
            ERROR_SUCCESS => Ok(Some(OpenRegistryKey(opened))),
            ERROR_FILE_NOT_FOUND => Ok(None),
            failure => Err(io::Error::from_raw_os_error(failure as i32)),
        }
    }

    fn make_key(&self, key: &str) -> io::Result<OpenRegistryKey> {
        let key = nul_terminated_utf16(OsStr::new(key));
        let mut made = std::ptr::null_mut();
        // SAFETY: the key is nul-terminated, the optional pointers may be null, and `made`
        // receives a key taken over below.
        succeeded(unsafe {
            RegCreateKeyExW(
                self.this_users_root,
                key.as_ptr(),
                0,
                std::ptr::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE | self.view,
                std::ptr::null(),
                &mut made,
                std::ptr::null_mut(),
            )
        })?;
        Ok(OpenRegistryKey(made))
    }

    fn register(&self, dll_path: &Path) -> Result<(), VirtualCameraRegistrationRefusal> {
        let dll_path_text = dll_path.to_str().ok_or_else(|| {
            VirtualCameraRegistrationRefusal::DllPathNotUnicode {
                path: dll_path.to_owned(),
            }
        })?;
        for entry in entries_registering(dll_path_text) {
            self.make_key(&entry.key)
                .and_then(|key| set_value(&key, entry.value_name, &entry.data))
                .map_err(refused_a_change_to(&entry.key))?;
        }
        Ok(())
    }

    fn unregister(&self) -> Result<(), VirtualCameraRegistrationRefusal> {
        for key in keys_the_camera_is_registered_under() {
            self.delete_key(&key).map_err(refused_a_change_to(&key))?;
        }
        for key in keys_shared_with_other_cameras() {
            self.delete_key_where_empty(&key)
                .map_err(refused_a_change_to(&key))?;
        }
        Ok(())
    }

    /// Delete `key` where it is there and holds neither a value nor another key.
    fn delete_key_where_empty(&self, key: &str) -> io::Result<()> {
        match self.open_key(key, KEY_READ)? {
            Some(opened) if is_empty(&opened)? => {}
            _ => return Ok(()),
        }
        // Windows refuses to delete a key that was given another meanwhile.
        self.delete_key_alone(key)
    }

    fn delete_key_alone(&self, key: &str) -> io::Result<()> {
        let key = nul_terminated_utf16(OsStr::new(key));
        // SAFETY: the key is nul-terminated.
        succeeded(unsafe { RegDeleteKeyExW(self.this_users_root, key.as_ptr(), self.view, 0) })
    }

    /// Delete `key` and everything under it, where it is there.
    fn delete_key(&self, key: &str) -> io::Result<()> {
        let Some(opened) = self.open_key(key, KEY_ALL_ACCESS)? else {
            return Ok(());
        };
        // SAFETY: the key is open, and a null name empties it.
        succeeded(unsafe { RegDeleteTreeW(opened.0, std::ptr::null()) })?;
        drop(opened);
        self.delete_key_alone(key)
    }
}

/// A registry key, closed when it drops.
struct OpenRegistryKey(HKEY);

impl Drop for OpenRegistryKey {
    fn drop(&mut self) {
        // SAFETY: the key is this value's own, closed once.
        unsafe { RegCloseKey(self.0) };
    }
}

fn succeeded(status: u32) -> io::Result<()> {
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(status as i32))
    }
}

fn refused_a_change_to(key: &str) -> impl FnOnce(io::Error) -> VirtualCameraRegistrationRefusal {
    move |error| VirtualCameraRegistrationRefusal::RegistryRefused {
        key: key.to_owned(),
        error,
    }
}

fn set_value(key: &OpenRegistryKey, name: &str, data: &RegistryData) -> io::Result<()> {
    let name = nul_terminated_utf16(OsStr::new(name));
    let (kind, bytes): (_, Vec<u8>) = match data {
        RegistryData::Text(text) => (
            REG_SZ,
            nul_terminated_utf16(OsStr::new(text))
                .iter()
                .flat_map(|unit| unit.to_le_bytes())
                .collect(),
        ),
        RegistryData::Binary(bytes) => (REG_BINARY, bytes.clone()),
    };
    // SAFETY: the key is open, the name is nul-terminated, and the bytes are as many as said.
    succeeded(unsafe {
        RegSetValueExW(
            key.0,
            name.as_ptr(),
            0,
            kind,
            bytes.as_ptr(),
            bytes.len() as u32,
        )
    })
}

fn is_empty(key: &OpenRegistryKey) -> io::Result<bool> {
    let (mut keys_inside, mut values) = (0, 0);
    // SAFETY: the key is open, the two counts are live, and the rest may be null.
    succeeded(unsafe {
        RegQueryInfoKeyW(
            key.0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
            &mut keys_inside,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut values,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    })?;
    Ok(keys_inside == 0 && values == 0)
}

/// The text of `key`'s default value, or `None` where it has none.
fn default_text_of(key: &OpenRegistryKey) -> io::Result<Option<String>> {
    const LONGEST_PATH_UTF16_UNITS: usize = 32_768;
    let mut text = vec![0_u16; LONGEST_PATH_UTF16_UNITS];
    let mut text_bytes = (text.len() * size_of::<u16>()) as u32;
    // SAFETY: the key is open, two null names ask for its default value, and the buffer holds the
    // bytes it is said to.
    let status = unsafe {
        RegGetValueW(
            key.0,
            std::ptr::null(),
            std::ptr::null(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            text.as_mut_ptr().cast(),
            &mut text_bytes,
        )
    };
    if status == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    succeeded(status)?;
    text.truncate(text_bytes as usize / size_of::<u16>());
    Ok(Some(
        String::from_utf16_lossy(&text)
            .trim_end_matches('\0')
            .to_owned(),
    ))
}

/// Whether the camera is listed for this user and the DLL its 64-bit programs load is there.
pub fn the_camera_is_registered_for_this_user() -> io::Result<bool> {
    let [x64, _] = every_architectures_registry();
    Ok(x64.registered_dll_path()?.is_some_and(|dll| dll.is_file()))
}

/// Install the DLLs in `carried_dlls_folder`, `x64` and `x86` inside it, and list the camera for
/// this user, answering the folder installed into. A camera listed before stays listed as it was
/// where this fails.
pub fn register_the_camera_for_this_user(
    carried_dlls_folder: &Path,
) -> Result<PathBuf, VirtualCameraRegistrationRefusal> {
    register_the_camera(
        carried_dlls_folder,
        &this_users_local_tatolab_folder()?.join(INSTALLED_CAMERAS_FOLDER_NAME),
        &every_architectures_registry(),
    )
}

/// Take the camera off this user's list and remove its DLLs, answering the folders left because a
/// program still has a DLL in them loaded.
pub fn unregister_the_camera_for_this_user()
-> Result<Vec<PathBuf>, VirtualCameraRegistrationRefusal> {
    unregister_the_camera(
        &this_users_local_tatolab_folder()?.join(INSTALLED_CAMERAS_FOLDER_NAME),
        &every_architectures_registry(),
    )
}

fn register_the_camera(
    carried_dlls_folder: &Path,
    installed_cameras_folder: &Path,
    registries: &[RegistryOfOneArchitecture],
) -> Result<PathBuf, VirtualCameraRegistrationRefusal> {
    let installed_folder = install_the_dlls(carried_dlls_folder, installed_cameras_folder)?;
    let registered_before = registries
        .iter()
        .map(RegistryOfOneArchitecture::registered_dll_path)
        .collect::<io::Result<Vec<_>>>()
        .map_err(refused_a_change_to(&camera_dll_path_key()))?;
    let registered = registries
        .iter()
        .try_for_each(|registry| {
            registry.register(&dll_in(&installed_folder, registry.architecture))
        })
        .and_then(|()| {
            refuse_an_architecture_given_another_ones_dll(&installed_folder, registries)
        });
    if let Err(refusal) = registered {
        for (registry, before) in registries.iter().zip(registered_before) {
            // What refused the change may refuse this too, and its own refusal says why.
            let _as_far_as_it_goes = match before {
                Some(dll_path) => registry.register(&dll_path),
                None => registry.unregister(),
            };
        }
        return Err(refusal);
    }
    let _until_a_later_install =
        remove_every_installed_camera_but(Some(&installed_folder), installed_cameras_folder);
    Ok(installed_folder)
}

fn refuse_an_architecture_given_another_ones_dll(
    installed_folder: &Path,
    registries: &[RegistryOfOneArchitecture],
) -> Result<(), VirtualCameraRegistrationRefusal> {
    for registry in registries {
        let registered = registry
            .registered_dll_path()
            .map_err(refused_a_change_to(&camera_dll_path_key()))?;
        if registered != Some(dll_in(installed_folder, registry.architecture)) {
            return Err(
                VirtualCameraRegistrationRefusal::ArchitecturesNotKeptApart {
                    architecture: registry.architecture.folder_name(),
                },
            );
        }
    }
    Ok(())
}

fn unregister_the_camera(
    installed_cameras_folder: &Path,
    registries: &[RegistryOfOneArchitecture],
) -> Result<Vec<PathBuf>, VirtualCameraRegistrationRefusal> {
    registries
        .iter()
        .try_for_each(RegistryOfOneArchitecture::unregister)?;
    Ok(remove_every_installed_camera_but(
        None,
        installed_cameras_folder,
    ))
}

fn dll_in(folder: &Path, architecture: ProgramArchitecture) -> PathBuf {
    folder
        .join(architecture.folder_name())
        .join(CAMERA_DLL_FILE_NAME)
}

/// Copy both DLLs into the folder of `installed_cameras_folder` their contents name.
fn install_the_dlls(
    carried_dlls_folder: &Path,
    installed_cameras_folder: &Path,
) -> Result<PathBuf, VirtualCameraRegistrationRefusal> {
    let mut dlls = Vec::new();
    let mut contents_hashed = Vec::new();
    for architecture in ProgramArchitecture::EVERY {
        let path = dll_in(carried_dlls_folder, architecture);
        let contents = std::fs::read(&path)
            .map_err(|error| VirtualCameraRegistrationRefusal::CarriedDllNotRead { path, error })?;
        contents_hashed.extend(fnv1a_64(&contents).to_le_bytes());
        dlls.push((architecture, contents));
    }
    let installed_folder =
        installed_cameras_folder.join(format!("{:016x}", fnv1a_64(&contents_hashed)));
    for (architecture, contents) in dlls {
        let path = dll_in(&installed_folder, architecture);
        write_the_dll(&path, &contents)
            .map_err(|error| VirtualCameraRegistrationRefusal::DllNotInstalled { path, error })?;
    }
    Ok(installed_folder)
}

/// Write the DLL whole, unless it is there already, as one a program has loaded cannot be written.
fn write_the_dll(path: &Path, contents: &[u8]) -> io::Result<()> {
    if std::fs::read(path).is_ok_and(|installed| installed == contents) {
        return Ok(());
    }
    if let Some(folder) = path.parent() {
        create_an_owner_only_directory_and_its_missing_parents(folder)?;
    }
    write_an_owner_only_file_whole(path, contents)
}

/// Remove the installed cameras other than `kept`, answering the folders that stay: a DLL a program
/// has loaded cannot be removed until a later install or removal finds it let go.
fn remove_every_installed_camera_but(
    kept: Option<&Path>,
    installed_cameras_folder: &Path,
) -> Vec<PathBuf> {
    let folders = match std::fs::read_dir(installed_cameras_folder) {
        Ok(folders) => folders,
        Err(missing) if missing.kind() == io::ErrorKind::NotFound => return Vec::new(),
        Err(_) => return vec![installed_cameras_folder.to_owned()],
    };
    let still_there: Vec<PathBuf> = folders
        .flatten()
        .map(|entry| entry.path())
        .filter(|folder| Some(folder.as_path()) != kept)
        .filter(|folder| {
            remove_a_folder_once_no_program_holds_it(folder)
                .inspect_err(|refused| {
                    tracing::debug!(folder = %folder.display(), %refused, "an earlier camera stays");
                })
                .is_err()
        })
        .collect();
    if kept.is_none()
        && still_there.is_empty()
        && remove_an_empty_folder_once_no_program_holds_it(installed_cameras_folder).is_err()
    {
        return vec![installed_cameras_folder.to_owned()];
    }
    still_there
}

#[cfg(test)]
mod tests;
