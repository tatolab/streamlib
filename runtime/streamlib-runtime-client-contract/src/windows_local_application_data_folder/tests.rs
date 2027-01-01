// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn the_folder_is_tatolab_inside_local_application_data() {
    assert_eq!(
        local_tatolab_folder_from(Some(r"C:\Users\someone\AppData\Local".into())),
        Ok(PathBuf::from(r"C:\Users\someone\AppData\Local\Tatolab"))
    );
}

#[test]
fn an_unset_or_empty_variable_is_refused_by_name() {
    for value in [None, Some(OsString::new())] {
        let refusal = local_tatolab_folder_from(value).unwrap_err();
        assert_eq!(refusal.to_string(), "LOCALAPPDATA is not set");
    }
}

#[test]
fn a_path_without_its_drive_is_refused_naming_it() {
    for value in [r"AppData\Local", r"\AppData\Local", r"C:AppData\Local"] {
        let refusal = local_tatolab_folder_from(Some(value.into())).unwrap_err();
        assert_eq!(
            refusal,
            LocalApplicationDataFolderRefusal::IsNotAnAbsolutePath {
                value: value.into()
            }
        );
    }
}
