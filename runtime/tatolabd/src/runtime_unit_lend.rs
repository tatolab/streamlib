// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::path::{Path, PathBuf};
#[cfg(target_os = "macos")]
use streamlib::sdk::node_interpreter::{
    APP_BUNDLE_CONTENTS_DIRECTORY_NAME, APP_BUNDLE_EXECUTABLE_DIRECTORY_NAME,
    LEND_DIRECTORY_RELATIVE_TO_THE_APP_BUNDLE_CONTENTS,
    app_bundle_contents_directory_holding_the_executable_directory,
    lend_directory_in_the_app_bundle_contents,
};
use streamlib::sdk::node_interpreter::{
    LEND_DIRECTORY_RELATIVE_TO_THE_RUNTIME_UNIT_ROOT,
    NODE_INTERPRETER_BOOTSTRAP_PATH_IN_THE_LEND_DIRECTORY, lend_directory_in_the_runtime_unit,
    node_interpreter_bootstrap_path,
};
use streamlib_runtime_client_contract::resolved_path::resolve_every_link_in;

/// The lend beside this process's own executable, canonical, or the refusal
/// naming where it was looked for.
pub(crate) fn the_lend_beside_this_executable() -> Result<PathBuf, String> {
    let this_executable = std::env::current_exe()
        .and_then(resolve_every_link_in)
        .map_err(|cannot_name_this_executable| {
            format!(
                "cannot name this executable's own path, so there is no lend to find beside it: \
                 {cannot_name_this_executable}"
            )
        })?;
    the_lend_beside_the_executable(&this_executable)
}

pub(crate) fn the_lend_beside_the_executable(
    canonical_executable: &Path,
) -> Result<PathBuf, String> {
    let executable_directory = canonical_executable.parent();
    #[cfg(target_os = "macos")]
    let lend_directory_in_the_app_bundle = executable_directory
        .and_then(app_bundle_contents_directory_holding_the_executable_directory)
        .map(lend_directory_in_the_app_bundle_contents);
    #[cfg(not(target_os = "macos"))]
    let lend_directory_in_the_app_bundle: Option<PathBuf> = None;
    let lend_directory_in_the_runtime_unit = executable_directory
        .and_then(Path::parent)
        .map(lend_directory_in_the_runtime_unit);
    let lend_directories_looked_at: Vec<PathBuf> = lend_directory_in_the_app_bundle
        .into_iter()
        .chain(lend_directory_in_the_runtime_unit)
        .collect();
    if lend_directories_looked_at.is_empty() {
        return Err(format!(
            "{} is not inside a runtime unit's `bin/`, so there is no lend beside it",
            canonical_executable.display()
        ));
    }
    let Some(lend_directory) = lend_directories_looked_at
        .iter()
        .find(|lend_directory| node_interpreter_bootstrap_path(lend_directory).is_file())
    else {
        return Err(no_lend_refusal_naming_where_it_looked(
            &lend_directories_looked_at,
        ));
    };
    resolve_every_link_in(lend_directory).map_err(|cannot_be_canonicalized| {
        format!(
            "the lend at {} cannot be canonicalized: {cannot_be_canonicalized}",
            lend_directory.display()
        )
    })
}

fn no_lend_refusal_naming_where_it_looked(lend_directories_looked_at: &[PathBuf]) -> String {
    let where_it_looked = lend_directories_looked_at
        .iter()
        .map(|lend_directory| lend_directory.display().to_string())
        .collect::<Vec<_>>()
        .join(", nor at ");
    let runtime_unit_shape = format!(
        "tatolabd runs from a runtime unit — `bin/tatolabd` beside \
         `{LEND_DIRECTORY_RELATIVE_TO_THE_RUNTIME_UNIT_ROOT}/`, as `cargo xtask build-runtime` \
         lays one out"
    );
    #[cfg(target_os = "macos")]
    if lend_directories_looked_at.len() > 1 {
        return format!(
            "no lend at {where_it_looked}: neither holds \
             {NODE_INTERPRETER_BOOTSTRAP_PATH_IN_THE_LEND_DIRECTORY}. {runtime_unit_shape}, \
             or from an app bundle — \
             `{APP_BUNDLE_CONTENTS_DIRECTORY_NAME}/{APP_BUNDLE_EXECUTABLE_DIRECTORY_NAME}/tatolabd` \
             beside `{APP_BUNDLE_CONTENTS_DIRECTORY_NAME}/\
             {LEND_DIRECTORY_RELATIVE_TO_THE_APP_BUNDLE_CONTENTS}/`"
        );
    }
    format!(
        "no lend at {where_it_looked}: it holds no \
         {NODE_INTERPRETER_BOOTSTRAP_PATH_IN_THE_LEND_DIRECTORY}. {runtime_unit_shape}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use streamlib::sdk::node_interpreter::BINARY_DIRECTORY_RELATIVE_TO_THE_RUNTIME_UNIT_ROOT;
    use streamlib_runtime_client_contract::process_umask_kept_from_iceoryx2_listener_binds::create_directory_and_its_missing_parents_at_the_process_umask;

    fn a_runtime_unit_with_its_lend(runtime_unit_root: &Path) -> PathBuf {
        let bootstrap =
            node_interpreter_bootstrap_path(&lend_directory_in_the_runtime_unit(runtime_unit_root));
        create_directory_and_its_missing_parents_at_the_process_umask(bootstrap.parent().unwrap())
            .unwrap();
        std::fs::write(&bootstrap, "").unwrap();
        tatolabd_in_the_runtime_unit(runtime_unit_root)
    }

    fn tatolabd_in_the_runtime_unit(runtime_unit_root: &Path) -> PathBuf {
        let binary_directory =
            runtime_unit_root.join(BINARY_DIRECTORY_RELATIVE_TO_THE_RUNTIME_UNIT_ROOT);
        create_directory_and_its_missing_parents_at_the_process_umask(&binary_directory).unwrap();
        binary_directory.join("tatolabd")
    }

    #[test]
    fn the_lend_is_found_beside_the_executables_bin_directory() {
        let runtime_unit = tempfile::TempDir::new().unwrap();
        let runtime_unit_root = resolve_every_link_in(runtime_unit.path()).unwrap();
        let executable = a_runtime_unit_with_its_lend(&runtime_unit_root);

        assert_eq!(
            the_lend_beside_the_executable(&executable).unwrap(),
            runtime_unit_root.join(LEND_DIRECTORY_RELATIVE_TO_THE_RUNTIME_UNIT_ROOT)
        );
    }

    #[test]
    fn an_executable_with_no_lend_beside_it_is_refused_naming_where_it_looked() {
        let not_a_runtime_unit = tempfile::TempDir::new().unwrap();
        let executable = tatolabd_in_the_runtime_unit(not_a_runtime_unit.path());

        let refusal = the_lend_beside_the_executable(&executable).unwrap_err();

        assert!(
            refusal.contains(
                &lend_directory_in_the_runtime_unit(not_a_runtime_unit.path())
                    .display()
                    .to_string()
            ),
            "{refusal}"
        );
        assert!(
            refusal.contains(NODE_INTERPRETER_BOOTSTRAP_PATH_IN_THE_LEND_DIRECTORY),
            "{refusal}"
        );
    }

    #[cfg(target_os = "macos")]
    /// An app bundle's `Contents` under `parent_directory`, with `tatolabd`'s
    /// directory made, and the path `tatolabd` would have in it.
    fn tatolabd_in_an_app_bundle(parent_directory: &Path) -> (PathBuf, PathBuf) {
        let app_bundle_contents = parent_directory
            .join("Tatolab.app")
            .join(APP_BUNDLE_CONTENTS_DIRECTORY_NAME);
        let executable_directory = app_bundle_contents.join(APP_BUNDLE_EXECUTABLE_DIRECTORY_NAME);
        create_directory_and_its_missing_parents_at_the_process_umask(&executable_directory)
            .unwrap();
        (app_bundle_contents, executable_directory.join("tatolabd"))
    }

    #[cfg(target_os = "macos")]
    fn lend_the_app_bundle(app_bundle_contents: &Path) {
        let bootstrap = node_interpreter_bootstrap_path(
            &lend_directory_in_the_app_bundle_contents(app_bundle_contents),
        );
        create_directory_and_its_missing_parents_at_the_process_umask(bootstrap.parent().unwrap())
            .unwrap();
        std::fs::write(&bootstrap, "").unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_lend_is_found_in_the_resources_of_the_app_bundle_holding_the_executable() {
        let temporary_directory = tempfile::TempDir::new().unwrap();
        let (app_bundle_contents, executable) =
            tatolabd_in_an_app_bundle(&resolve_every_link_in(temporary_directory.path()).unwrap());
        lend_the_app_bundle(&app_bundle_contents);

        assert_eq!(
            the_lend_beside_the_executable(&executable).unwrap(),
            app_bundle_contents.join(LEND_DIRECTORY_RELATIVE_TO_THE_APP_BUNDLE_CONTENTS)
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_app_bundles_lend_is_preferred_over_a_runtime_unit_shaped_lend_in_contents() {
        let temporary_directory = tempfile::TempDir::new().unwrap();
        let (app_bundle_contents, executable) =
            tatolabd_in_an_app_bundle(&resolve_every_link_in(temporary_directory.path()).unwrap());
        lend_the_app_bundle(&app_bundle_contents);
        a_runtime_unit_with_its_lend(&app_bundle_contents);

        assert_eq!(
            the_lend_beside_the_executable(&executable).unwrap(),
            lend_directory_in_the_app_bundle_contents(&app_bundle_contents)
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_app_bundle_with_no_lend_is_refused_naming_both_places_it_looked() {
        let temporary_directory = tempfile::TempDir::new().unwrap();
        let (app_bundle_contents, executable) =
            tatolabd_in_an_app_bundle(temporary_directory.path());

        let refusal = the_lend_beside_the_executable(&executable).unwrap_err();

        for place_looked_at in [
            lend_directory_in_the_app_bundle_contents(&app_bundle_contents),
            lend_directory_in_the_runtime_unit(&app_bundle_contents),
        ] {
            assert!(
                refusal.contains(&place_looked_at.display().to_string()),
                "{refusal}"
            );
        }
        assert!(
            refusal.contains(NODE_INTERPRETER_BOOTSTRAP_PATH_IN_THE_LEND_DIRECTORY),
            "{refusal}"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_macos_directory_outside_contents_is_not_an_app_bundle() {
        let not_an_app_bundle = tempfile::TempDir::new().unwrap();
        let executable_directory = not_an_app_bundle
            .path()
            .join("Elsewhere")
            .join(APP_BUNDLE_EXECUTABLE_DIRECTORY_NAME);
        create_directory_and_its_missing_parents_at_the_process_umask(&executable_directory)
            .unwrap();

        let refusal =
            the_lend_beside_the_executable(&executable_directory.join("tatolabd")).unwrap_err();

        assert!(
            !refusal.contains(LEND_DIRECTORY_RELATIVE_TO_THE_APP_BUNDLE_CONTENTS),
            "{refusal}"
        );
        assert!(refusal.contains("it holds no"), "{refusal}");
    }

    #[test]
    fn a_lend_directory_without_the_bootstrap_is_refused() {
        let runtime_unit = tempfile::TempDir::new().unwrap();
        let lend_directory = lend_directory_in_the_runtime_unit(runtime_unit.path());
        create_directory_and_its_missing_parents_at_the_process_umask(
            node_interpreter_bootstrap_path(&lend_directory)
                .parent()
                .unwrap(),
        )
        .unwrap();

        let refusal =
            the_lend_beside_the_executable(&tatolabd_in_the_runtime_unit(runtime_unit.path()))
                .unwrap_err();

        assert!(refusal.contains("no lend at"), "{refusal}");
    }
}
