// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use streamlib_windows_virtual_camera_contract::registration::{
    camera_class_key, camera_listing_key,
};

use super::*;

/// A key of this user's that stands for the whole of `HKEY_CURRENT_USER`, one per architecture as
/// Windows keeps no views apart there, removed when the test ends. Nothing lists a camera from it.
struct RegistryOfTheTest {
    key: String,
    of_each_architecture: Vec<OpenRegistryKey>,
}

impl RegistryOfTheTest {
    fn new(test: &str) -> Self {
        let key = format!(r"Software\Tatolab Tests\{test} {}", std::process::id());
        let of_each_architecture = ProgramArchitecture::EVERY
            .map(|architecture| {
                let [this_users, _] = every_architectures_registry();
                this_users
                    .make_key(&format!(r"{key}\{}", architecture.folder_name()))
                    .unwrap()
            })
            .into();
        Self {
            key,
            of_each_architecture,
        }
    }

    fn registries(&self) -> Vec<RegistryOfOneArchitecture> {
        ProgramArchitecture::EVERY
            .into_iter()
            .zip(&self.of_each_architecture)
            .map(|(architecture, key)| RegistryOfOneArchitecture {
                architecture,
                this_users_root: key.0,
                view: KEY_WOW64_64KEY,
            })
            .collect()
    }

    fn registered_dll_paths(&self) -> Vec<Option<PathBuf>> {
        self.registries()
            .iter()
            .map(|registry| registry.registered_dll_path().unwrap())
            .collect()
    }
}

impl Drop for RegistryOfTheTest {
    fn drop(&mut self) {
        self.of_each_architecture.clear();
        let [this_users, _] = every_architectures_registry();
        this_users.delete_key(&self.key).unwrap();
    }
}

fn a_unit_carrying(dll_contents: &str) -> tempfile::TempDir {
    let carried = tempfile::tempdir().unwrap();
    for architecture in ProgramArchitecture::EVERY {
        let dll = dll_in(carried.path(), architecture);
        create_an_owner_only_directory_and_its_missing_parents(dll.parent().unwrap()).unwrap();
        std::fs::write(dll, format!("{dll_contents} {architecture:?}")).unwrap();
    }
    carried
}

fn folders_in(folder: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect()
}

/// Shared to read, and not to write or delete.
fn held_as_a_program_holds_a_dll_it_loaded(dll: &Path) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 1;
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(dll)
        .unwrap()
}

#[test]
fn each_architecture_is_registered_with_the_dll_built_for_it_and_removed_whole() {
    let registry = RegistryOfTheTest::new("registered-and-removed");
    let unit = a_unit_carrying("the camera");
    let user = tempfile::tempdir().unwrap();
    let cameras = user.path().join(INSTALLED_CAMERAS_FOLDER_NAME);

    let installed = register_the_camera(unit.path(), &cameras, &registry.registries()).unwrap();

    assert_eq!(folders_in(&cameras), std::slice::from_ref(&installed));
    for (registry, architecture) in registry.registries().iter().zip(ProgramArchitecture::EVERY) {
        let dll = dll_in(&installed, architecture);
        assert_eq!(registry.registered_dll_path().unwrap(), Some(dll.clone()));
        assert_eq!(
            std::fs::read_to_string(dll).unwrap(),
            format!("the camera {architecture:?}")
        );
        assert!(
            registry
                .open_key(&camera_listing_key(), KEY_READ)
                .unwrap()
                .is_some()
        );
    }

    let left = unregister_the_camera(&cameras, &registry.registries()).unwrap();
    assert_eq!(left, Vec::<PathBuf>::new());
    assert!(!cameras.exists());
    for registry in registry.registries() {
        for key in [camera_class_key(), camera_listing_key()]
            .into_iter()
            .chain(keys_shared_with_other_cameras())
        {
            assert!(
                registry.open_key(&key, KEY_READ).unwrap().is_none(),
                "{key}"
            );
        }
    }
    unregister_the_camera(&cameras, &registry.registries()).unwrap();
}

#[test]
fn an_update_never_touches_a_dll_a_program_has_loaded() {
    let registry = RegistryOfTheTest::new("updated");
    let user = tempfile::tempdir().unwrap();
    let old_unit = a_unit_carrying("the old camera");
    let old = register_the_camera(old_unit.path(), user.path(), &registry.registries()).unwrap();
    let loaded = held_as_a_program_holds_a_dll_it_loaded(&dll_in(&old, ProgramArchitecture::X64));
    assert_eq!(
        register_the_camera(old_unit.path(), user.path(), &registry.registries()).unwrap(),
        old
    );

    let new_unit = a_unit_carrying("the new camera");
    let new = register_the_camera(new_unit.path(), user.path(), &registry.registries()).unwrap();
    assert_ne!(new, old);
    assert_eq!(
        registry.registered_dll_paths(),
        ProgramArchitecture::EVERY.map(|architecture| Some(dll_in(&new, architecture)))
    );
    assert!(dll_in(&old, ProgramArchitecture::X64).is_file());

    drop(loaded);
    register_the_camera(new_unit.path(), user.path(), &registry.registries()).unwrap();
    assert_eq!(folders_in(user.path()), [new]);
}

#[test]
fn a_removal_names_the_folder_a_program_still_has_open_and_the_next_one_finishes_it() {
    let registry = RegistryOfTheTest::new("still-open");
    let user = tempfile::tempdir().unwrap();
    let cameras = user.path().join(INSTALLED_CAMERAS_FOLDER_NAME);
    let unit = a_unit_carrying("the camera");
    let installed = register_the_camera(unit.path(), &cameras, &registry.registries()).unwrap();
    let loaded =
        held_as_a_program_holds_a_dll_it_loaded(&dll_in(&installed, ProgramArchitecture::X86));

    let left = unregister_the_camera(&cameras, &registry.registries()).unwrap();

    assert_eq!(left, [installed]);
    assert_eq!(registry.registered_dll_paths(), [None, None]);
    drop(loaded);
    let left = unregister_the_camera(&cameras, &registry.registries()).unwrap();
    assert_eq!(left, Vec::<PathBuf>::new());
    assert!(!cameras.exists());
}

#[test]
fn a_removal_leaves_another_camera_of_this_users_listed() {
    let registry = RegistryOfTheTest::new("another-camera");
    let user = tempfile::tempdir().unwrap();
    let [listed_cameras, category] = keys_shared_with_other_cameras();
    let another_camera = format!(r"{listed_cameras}\{{another}}");
    let [first, second] = <[_; 2]>::try_from(registry.registries()).ok().unwrap();
    first.make_key(&another_camera).unwrap();
    let a_value = RegistryData::Text("someone's".to_owned());
    set_value(&second.make_key(&category).unwrap(), "", &a_value).unwrap();
    let unit = a_unit_carrying("the camera");
    register_the_camera(unit.path(), user.path(), &registry.registries()).unwrap();

    unregister_the_camera(user.path(), &registry.registries()).unwrap();

    let is_there = |registry: &RegistryOfOneArchitecture, key: &str| {
        registry.open_key(key, KEY_READ).unwrap().is_some()
    };
    assert!(is_there(&first, &another_camera));
    assert!(is_there(&second, &category));
    assert!(!is_there(&second, &listed_cameras));
}

#[test]
fn a_dll_path_not_written_in_unicode_is_refused_naming_it() {
    use std::os::windows::ffi::OsStringExt;
    const HALF_A_SURROGATE_PAIR: u16 = 0xD800;
    let registry = RegistryOfTheTest::new("not-unicode");
    let folder =
        Path::new(r"C:\Users").join(std::ffi::OsString::from_wide(&[HALF_A_SURROGATE_PAIR]));
    let dll_path = dll_in(&folder, ProgramArchitecture::X64);

    let refusal = registry.registries()[0].register(&dll_path).unwrap_err();

    assert!(
        matches!(
            &refusal,
            VirtualCameraRegistrationRefusal::DllPathNotUnicode { path } if *path == dll_path
        ),
        "{refusal}"
    );
    assert_eq!(registry.registered_dll_paths(), [None, None]);
}

#[test]
fn a_refused_registration_leaves_the_earlier_one_as_it_was() {
    let registry = RegistryOfTheTest::new("refused");
    let user = tempfile::tempdir().unwrap();
    let old_unit = a_unit_carrying("the old camera");
    register_the_camera(old_unit.path(), user.path(), &registry.registries()).unwrap();
    let before = registry.registered_dll_paths();

    let mut registries = registry.registries();
    registries.push(RegistryOfOneArchitecture {
        architecture: ProgramArchitecture::X86,
        this_users_root: std::ptr::null_mut(),
        view: KEY_WOW64_32KEY,
    });
    let new_unit = a_unit_carrying("the new camera");
    let refusal = register_the_camera(new_unit.path(), user.path(), &registries).unwrap_err();

    assert!(
        matches!(
            refusal,
            VirtualCameraRegistrationRefusal::RegistryRefused { .. }
        ),
        "{refusal}"
    );
    assert_eq!(registry.registered_dll_paths(), before);
    assert!(before.iter().flatten().all(|dll| dll.is_file()));
}

#[test]
fn a_unit_without_both_dlls_is_refused_naming_the_missing_one() {
    let registry = RegistryOfTheTest::new("unit-without");
    let user = tempfile::tempdir().unwrap();
    let unit = a_unit_carrying("the camera");
    let missing = dll_in(unit.path(), ProgramArchitecture::X86);
    std::fs::remove_file(&missing).unwrap();

    let refusal =
        register_the_camera(unit.path(), user.path(), &registry.registries()).unwrap_err();

    assert!(
        refusal.to_string().contains(&missing.display().to_string()),
        "{refusal}"
    );
    assert_eq!(registry.registered_dll_paths(), [None, None]);
}

#[test]
fn architectures_that_share_one_registry_are_refused_and_left_with_no_camera() {
    let registry = RegistryOfTheTest::new("shared");
    let user = tempfile::tempdir().unwrap();
    let mut registries = registry.registries();
    registries[1].this_users_root = registries[0].this_users_root;

    let refusal = register_the_camera(
        a_unit_carrying("the camera").path(),
        user.path(),
        &registries,
    )
    .unwrap_err();

    assert!(
        matches!(
            refusal,
            VirtualCameraRegistrationRefusal::ArchitecturesNotKeptApart {
                architecture: "x64"
            }
        ),
        "{refusal}"
    );
    assert_eq!(registry.registered_dll_paths(), [None, None]);
}

#[test]
fn a_registration_that_cannot_be_read_is_left_as_it_is() {
    let registry = RegistryOfTheTest::new("not-read");
    let unit = a_unit_carrying("the camera");
    let user = tempfile::tempdir().unwrap();
    let [x64, x86] = &registry.registries()[..] else {
        unreachable!("a registry for each architecture")
    };
    let not_a_path = x86.make_key(&camera_dll_path_key()).unwrap();
    set_value(&not_a_path, "", &RegistryData::Binary(vec![1, 2, 3])).unwrap();

    let refusal = register_the_camera(
        unit.path(),
        &user.path().join(INSTALLED_CAMERAS_FOLDER_NAME),
        &registry.registries(),
    )
    .unwrap_err();

    assert!(
        matches!(
            refusal,
            VirtualCameraRegistrationRefusal::RegistryRefused { .. }
        ),
        "{refusal}"
    );
    assert_eq!(x64.registered_dll_path().unwrap(), None);
    assert!(x86.registered_dll_path().is_err());
}
