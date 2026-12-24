// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

/// On macOS the first candidate is vulkanalia's own platform name, so a
/// host that already resolves it is unaffected by the search list existing.
#[cfg(target_os = "macos")]
#[test]
fn the_vulkan_loader_search_list_starts_at_the_platform_default_name() {
    let candidate_paths = vulkan_loader_library_candidate_paths();

    assert_eq!(
        candidate_paths.first().map(|path| path.as_os_str()),
        Some(std::ffi::OsStr::new(LIBRARY)),
        "the platform default must stay first so an already-resolving host is unchanged"
    );
}

/// Apple needs more than the bare name: dyld's default search path excludes
/// Homebrew's prefix on Apple Silicon, so `libvulkan.dylib` alone resolves
/// nothing on a stock machine with the loader installed.
#[cfg(target_os = "macos")]
#[test]
fn the_vulkan_loader_search_list_reaches_a_stock_homebrew_install() {
    let candidate_paths: Vec<String> = vulkan_loader_library_candidate_paths()
        .iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect();

    assert!(
        candidate_paths
            .iter()
            .any(|path| path == "/opt/homebrew/lib/libvulkan.dylib"),
        "a Homebrew install must be reachable: {candidate_paths:?}"
    );
}

/// A stock Mac has no loader of its own, so the one the wheel carries is
/// tried before the Homebrew prefixes listed explicitly. A bare soname dyld
/// resolves, or an exported `VULKAN_SDK`, still comes first.
#[cfg(target_os = "macos")]
#[test]
fn the_loader_the_wheel_carries_is_tried_before_any_homebrew_prefix() {
    let candidate_paths: Vec<String> = vulkan_loader_library_candidate_paths()
        .iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    let bundled_loader_suffix = format!(
        "/{BUNDLED_VULKAN_DRIVER_DIRECTORY_NAME}/{VERSIONED_VULKAN_LOADER_LIBRARY_FILE_NAME}"
    );

    let bundled_loader_position = candidate_paths
        .iter()
        .position(|path| path.ends_with(&bundled_loader_suffix))
        .unwrap_or_else(|| panic!("the wheel's own loader is not searched: {candidate_paths:?}"));
    let first_homebrew_position = candidate_paths
        .iter()
        .position(|path| path.starts_with("/opt/homebrew/"))
        .unwrap_or_else(|| panic!("no Homebrew prefix is searched: {candidate_paths:?}"));

    assert!(
        bundled_loader_position < first_homebrew_position,
        "the wheel's loader must come before Homebrew's: {candidate_paths:?}"
    );
}

/// The bundled loader is looked for beside the image this crate is linked
/// into — for the wheel, `_engine`'s own directory.
#[test]
fn the_bundled_loader_is_looked_for_beside_the_image_this_code_is_in() {
    let directory_of_this_image = directory_of_the_image_this_code_is_in()
        .expect("the dynamic linker names the image a function of this test binary is in");
    let bundled_loader_path =
        vulkan_loader_library_bundled_beside_the_image_in(&directory_of_this_image);
    let running_test_binary = std::env::current_exe().expect("the test binary has a path");

    assert_eq!(
        bundled_loader_path
            .parent()
            .and_then(std::path::Path::parent)
            .map(std::fs::canonicalize)
            .transpose()
            .expect("the image's directory exists"),
        running_test_binary
            .parent()
            .map(std::fs::canonicalize)
            .transpose()
            .expect("exists"),
        "the loader must be looked for in the directory of the image this code is in"
    );
}

/// A binary that links the engine statically, in a runtime unit's `bin/`,
/// finds the loader in the lend beside `bin/`, right after the one beside
/// the image itself — the same rule `tatolabd` finds its lend by.
#[test]
fn the_lent_loader_is_looked_for_in_the_lend_beside_the_binary_directory_of_this_image() {
    let directory_of_this_image = directory_of_the_image_this_code_is_in()
        .expect("the dynamic linker names the image a function of this test binary is in");
    let lent_loader_path =
        vulkan_loader_library_in_the_lend_beside_the_binary_directory(&directory_of_this_image)
            .expect("the test binary's directory has a parent");

    assert_eq!(
        lent_loader_path,
        directory_of_this_image
            .parent()
            .expect("the test binary's directory has a parent")
            .join(crate::runtime_unit_layout::LEND_DIRECTORY_RELATIVE_TO_THE_RUNTIME_UNIT_ROOT)
            .join(crate::runtime_unit_layout::LENT_RUNTIME_PACKAGE_RELATIVE_TO_THE_LEND)
            .join(BUNDLED_VULKAN_DRIVER_DIRECTORY_NAME)
            .join(VERSIONED_VULKAN_LOADER_LIBRARY_FILE_NAME),
    );

    let candidate_paths: Vec<std::path::PathBuf> = vulkan_loader_library_candidate_paths()
        .into_iter()
        .map(std::path::PathBuf::from)
        .collect();
    let beside_the_image_position = candidate_paths
        .iter()
        .position(|path| {
            *path == vulkan_loader_library_bundled_beside_the_image_in(&directory_of_this_image)
        })
        .unwrap_or_else(|| panic!("the loader beside the image is not searched"));
    assert_eq!(
        candidate_paths.get(beside_the_image_position + 1),
        Some(&lent_loader_path),
        "the lend's loader must come right after the one beside the image: \
         {candidate_paths:?}"
    );
}

/// `tatolabd` in an app bundle's `Contents/MacOS` finds the loader among the
/// bundle's `Frameworks/`, right after the runtime-unit lend's candidate and
/// before any Homebrew prefix.
#[cfg(target_os = "macos")]
#[test]
fn the_app_bundles_loader_is_looked_for_right_after_the_lent_loader_for_an_image_in_contents_macos()
{
    let app_bundle_executable_directory =
        std::path::Path::new("/Applications/Tatolab.app/Contents/MacOS");
    let candidate_paths: Vec<std::path::PathBuf> =
        macos_vulkan_loader_library_candidate_paths_for_the_image_in(Some(
            app_bundle_executable_directory,
        ))
        .into_iter()
        .map(std::path::PathBuf::from)
        .collect();
    let app_bundle_loader_path = std::path::PathBuf::from(
        "/Applications/Tatolab.app/Contents/Frameworks/tatolab-runtime/_vulkan_driver/\
         libvulkan.1.dylib",
    );
    let lent_loader_path = vulkan_loader_library_in_the_lend_beside_the_binary_directory(
        app_bundle_executable_directory,
    )
    .expect("Contents/MacOS has a parent");

    let lent_loader_position = candidate_paths
        .iter()
        .position(|path| *path == lent_loader_path)
        .unwrap_or_else(|| panic!("the lent loader is not searched: {candidate_paths:?}"));
    assert_eq!(
        candidate_paths.get(lent_loader_position + 1),
        Some(&app_bundle_loader_path),
        "the app bundle's loader must come right after the lend's: {candidate_paths:?}"
    );
    let first_homebrew_position = candidate_paths
        .iter()
        .position(|path| path.starts_with("/opt/homebrew/"))
        .unwrap_or_else(|| panic!("no Homebrew prefix is searched: {candidate_paths:?}"));
    assert!(
        lent_loader_position + 1 < first_homebrew_position,
        "the app bundle's loader must come before Homebrew's: {candidate_paths:?}"
    );
}

/// An image outside an app bundle's `Contents/MacOS` adds no app bundle
/// candidate, so the search list of the wheel and of a runtime unit's
/// `bin/` is unchanged.
#[cfg(target_os = "macos")]
#[test]
fn an_image_outside_an_app_bundle_adds_no_app_bundle_loader_candidate() {
    for directory_of_the_image in [
        "/opt/tatolab-runtime/bin",
        "/Users/someone/MacOS",
        "/Applications/Tatolab.app/Contents/Resources",
    ] {
        assert_eq!(
            vulkan_loader_library_in_the_app_bundle_holding_the_image_directory(
                std::path::Path::new(directory_of_the_image)
            ),
            None,
            "{directory_of_the_image}"
        );
    }
    let candidate_paths = macos_vulkan_loader_library_candidate_paths_for_the_image_in(Some(
        std::path::Path::new("/opt/tatolab-runtime/bin"),
    ));
    assert!(
        !candidate_paths
            .iter()
            .any(|path| path.to_string_lossy().contains("/Frameworks/")),
        "{candidate_paths:?}"
    );
}

/// The image's directory is canonical, as `tatolabd`'s own path is when it
/// finds its lend, so both name the same runtime unit.
#[test]
fn the_directory_of_this_image_is_canonical() {
    let directory_of_this_image = directory_of_the_image_this_code_is_in()
        .expect("the dynamic linker names the image a function of this test binary is in");

    assert_eq!(
        std::fs::canonicalize(&directory_of_this_image).expect("the image's directory exists"),
        directory_of_this_image
    );
}

/// Linux tries the bare soname, then the loader beside the image, then the
/// lend's beside `bin/` — and nothing else, so no package manager's prefix
/// is ever named.
#[cfg(target_os = "linux")]
#[test]
fn the_linux_search_list_is_the_loader_beside_the_image_then_the_lends_then_the_bare_soname() {
    assert_eq!(LIBRARY, VERSIONED_VULKAN_LOADER_LIBRARY_FILE_NAME);
    assert_eq!(
        linux_vulkan_loader_library_candidate_paths_for_the_image_in(Some(std::path::Path::new(
            "/opt/tatolab-runtime/bin"
        ))),
        [
            "/opt/tatolab-runtime/bin/_vulkan_driver/libvulkan.so.1",
            "/opt/tatolab-runtime/lib/tatolab/lend/tatolab/runtime/_vulkan_driver/libvulkan.so.1",
            "libvulkan.so.1",
        ]
        .map(std::ffi::OsString::from)
    );
    assert_eq!(
        linux_vulkan_loader_library_candidate_paths_for_the_image_in(None),
        [std::ffi::OsString::from(LIBRARY)]
    );

    let directory_of_this_image = directory_of_the_image_this_code_is_in()
        .expect("the dynamic linker names the image a function of this test binary is in");
    let mut expected_candidate_paths =
        vulkan_loader_libraries_the_runtime_unit_carries_for_the_image_in(&directory_of_this_image);
    expected_candidate_paths.push(std::ffi::OsString::from(LIBRARY));
    assert_eq!(
        vulkan_loader_library_candidate_paths(),
        expected_candidate_paths
    );
}

/// Carries the `argv[0]` the parent test started this test binary with.
#[cfg(target_os = "linux")]
const SUBSTITUTED_ARGV0_ENVIRONMENT_VARIABLE: &str =
    "STREAMLIB_VULKAN_LOADER_SEARCH_TEST_SUBSTITUTED_ARGV0";

/// A `tatolabd` started by a bare name or a relative path still finds the
/// lend beside its own `bin/`: the main executable's directory comes from
/// the kernel, not from the `argv[0]` glibc's `dladdr` reports.
#[cfg(target_os = "linux")]
#[test]
fn the_main_executables_directory_is_its_own_whatever_argv0_started_it() {
    use std::os::unix::process::CommandExt;

    let substituted_argv0 = "a-bare-name-no-directory-holds";
    let child_test_run = std::process::Command::new(
        std::env::current_exe().expect("the test binary has a path"),
    )
    .arg0(substituted_argv0)
    .args([
        "--exact",
        "--ignored",
        "vulkan_loader_library::tests::the_main_executables_directory_under_a_substituted_argv0",
    ])
    .env(SUBSTITUTED_ARGV0_ENVIRONMENT_VARIABLE, substituted_argv0)
    .current_dir(std::env::temp_dir())
    .output()
    .expect("the test binary starts again");
    let child_test_output = format!(
        "{}{}",
        String::from_utf8_lossy(&child_test_run.stdout),
        String::from_utf8_lossy(&child_test_run.stderr)
    );

    assert!(child_test_run.status.success(), "{child_test_output}");
    assert!(
        child_test_output.contains("1 passed"),
        "the child test did not run: {child_test_output}"
    );
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "run by the_main_executables_directory_is_its_own_whatever_argv0_started_it"]
fn the_main_executables_directory_under_a_substituted_argv0() {
    if let Some(substituted_argv0) = std::env::var_os(SUBSTITUTED_ARGV0_ENVIRONMENT_VARIABLE) {
        let image_containing_this_code =
            image_containing_the_address(path_of_the_image_this_code_is_in as *const libc::c_void)
                .expect("dladdr names the image");
        assert_eq!(
            image_containing_this_code
                .path_as_the_dynamic_linker_names_it
                .as_os_str(),
            substituted_argv0,
            "glibc names the main executable by its argv[0]"
        );
    }

    assert_eq!(
        directory_of_the_image_this_code_is_in(),
        std::env::current_exe()
            .expect("the test binary has a path")
            .parent()
            .map(std::fs::canonicalize)
            .transpose()
            .expect("the test binary's directory exists")
    );
}
