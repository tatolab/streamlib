// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Where a runtime unit lays out what it carries: `bin/` beside the lend, the
//! browser host and the sample projects beside the lend, and the bundled Vulkan
//! driver and the Slang shader compiler beside `_engine` in the lent
//! `tatolab/runtime/`. Also where the macOS app bundle lays the same unit out:
//! binaries in `Contents/MacOS`, the lend in `Contents/Resources/lend`, and the
//! lend's Mach-Os in `Contents/Frameworks/tatolab-runtime`.
//!
//! Standard library only: `xtask` includes this file by path to lay out the
//! same unit `tatolabd` and the Vulkan loader search find their way around.

use std::path::{Path, PathBuf};

/// The directory holding the runtime unit's binaries, relative to its root.
pub const BINARY_DIRECTORY_RELATIVE_TO_THE_RUNTIME_UNIT_ROOT: &str = "bin";

/// The uv the runtime makes every project's `.venv` with, in the runtime
/// unit's `bin/` and the app bundle's `Contents/MacOS` beside `tatolabd`.
pub const RUNTIME_UNIT_UV_EXECUTABLE_FILE_NAME: &str = if cfg!(windows) { "uv.exe" } else { "uv" };

/// The TypeScript compiler a project's views and controls are checked with,
/// relative to the directory `tatolabd` sits in. It reads its library files
/// from the directory its own real path sits in, so they travel with it there.
pub const RUNTIME_UNIT_TYPESCRIPT_COMPILER_RELATIVE_TO_THE_BINARY_DIRECTORY: &str = if cfg!(windows)
{
    "typescript/tsc.exe"
} else {
    "typescript/tsc"
};

/// The linter a project's views and controls are checked with, beside
/// `tatolabd`.
pub const RUNTIME_UNIT_LINTER_EXECUTABLE_FILE_NAME: &str = if cfg!(windows) {
    "oxlint.exe"
} else {
    "oxlint"
};

/// Perfetto's trace processor, which answers questions of a performance recording, beside
/// `tatolabd`.
pub const RUNTIME_UNIT_TRACE_PROCESSOR_EXECUTABLE_FILE_NAME: &str = if cfg!(windows) {
    "trace_processor_shell.exe"
} else {
    "trace_processor_shell"
};

/// The lend directory, relative to the runtime unit's root.
pub const LEND_DIRECTORY_RELATIVE_TO_THE_RUNTIME_UNIT_ROOT: &str = "lib/tatolab/lend";

/// The directory the browser host and the CEF runtime it loads are staged in,
/// beside the lend.
pub const BROWSER_HOST_DIRECTORY_NAME: &str = "browser-host";

/// The browser host's executable, in its directory.
pub const BROWSER_HOST_EXECUTABLE_FILE_NAME: &str = if cfg!(windows) {
    "tatolab-browser-host.exe"
} else {
    "tatolab-browser-host"
};

/// The name a node leases the browser host by, as `tatolab-browser` spells it.
pub const BROWSER_HOST_SHARED_NATIVE_SERVICE_NAME: &str = "browser-host";

/// The video codec host's executable, in the runtime unit's `bin/` beside
/// `tatolabd`.
pub const VIDEO_CODEC_HOST_EXECUTABLE_FILE_NAME: &str = if cfg!(windows) {
    "tatolab-video-codec-host.exe"
} else {
    "tatolab-video-codec-host"
};

/// The name a video encoder or decoder node leases the video codec host by.
pub const VIDEO_CODEC_HOST_SHARED_NATIVE_SERVICE_NAME: &str = "video-codec-host";

/// The lent `tatolab.runtime` package, relative to the lend.
pub const LENT_RUNTIME_PACKAGE_RELATIVE_TO_THE_LEND: &str = "tatolab/runtime";

/// The bundled Vulkan driver's directory, beside `_engine` in the runtime
/// package — in the wheel and in the lend alike.
pub const BUNDLED_VULKAN_DRIVER_DIRECTORY_NAME: &str = "_vulkan_driver";

#[cfg(target_os = "macos")]
mod bundled_vulkan_driver_file_names_on_this_platform {
    /// The Vulkan loader's versioned soname: the bare name dyld searches for,
    /// and the loader the bundled Vulkan driver directory carries.
    pub const VERSIONED_VULKAN_LOADER_LIBRARY_FILE_NAME: &str = "libvulkan.1.dylib";

    /// MoltenVK, the driver the bundled Vulkan driver directory carries.
    pub const BUNDLED_VULKAN_DRIVER_LIBRARY_FILE_NAME: &str = "libMoltenVK.dylib";

    /// The ICD manifest naming MoltenVK to the Vulkan loader.
    pub const BUNDLED_ICD_MANIFEST_FILE_NAME: &str = "MoltenVK_icd.json";
}

#[cfg(target_os = "linux")]
mod bundled_vulkan_driver_file_names_on_this_platform {
    /// The Vulkan loader's versioned soname: the bare name the dynamic linker
    /// searches for, and the loader the bundled Vulkan driver directory carries.
    pub const VERSIONED_VULKAN_LOADER_LIBRARY_FILE_NAME: &str = "libvulkan.so.1";

    /// Mesa's lavapipe, the driver the bundled Vulkan driver directory carries.
    pub const BUNDLED_VULKAN_DRIVER_LIBRARY_FILE_NAME: &str = "libvulkan_lvp.so";

    /// The ICD manifest naming lavapipe to the Vulkan loader, as Mesa names it
    /// on x86_64, the one Linux build.
    pub const BUNDLED_ICD_MANIFEST_FILE_NAME: &str = "lvp_icd.x86_64.json";
}

#[cfg(windows)]
mod bundled_vulkan_driver_file_names_on_this_platform {
    /// The Vulkan loader's file name: the bare name Windows searches for, and
    /// the loader the bundled Vulkan driver directory carries.
    pub const VERSIONED_VULKAN_LOADER_LIBRARY_FILE_NAME: &str = "vulkan-1.dll";

    /// Mesa's lavapipe, the driver the bundled Vulkan driver directory carries.
    pub const BUNDLED_VULKAN_DRIVER_LIBRARY_FILE_NAME: &str = "vulkan_lvp.dll";

    /// The ICD manifest naming lavapipe to the Vulkan loader, as Mesa names it
    /// on x86_64.
    pub const BUNDLED_ICD_MANIFEST_FILE_NAME: &str = "lvp_icd.x86_64.json";
}

pub use bundled_vulkan_driver_file_names_on_this_platform::{
    BUNDLED_ICD_MANIFEST_FILE_NAME, BUNDLED_VULKAN_DRIVER_LIBRARY_FILE_NAME,
    VERSIONED_VULKAN_LOADER_LIBRARY_FILE_NAME,
};

/// Every file the bundled Vulkan driver directory holds.
pub const BUNDLED_VULKAN_DRIVER_FILE_NAMES: [&str; 3] = [
    VERSIONED_VULKAN_LOADER_LIBRARY_FILE_NAME,
    BUNDLED_VULKAN_DRIVER_LIBRARY_FILE_NAME,
    BUNDLED_ICD_MANIFEST_FILE_NAME,
];

/// The Visual C++ runtime's directory on Windows, beside `_engine` in the
/// runtime package, from where an extension module that needs it loads it.
pub const BUNDLED_VISUAL_CPP_RUNTIME_DIRECTORY_NAME: &str = "_visual_cpp_runtime";

/// The Slang shader compiler's directory, beside `_engine` in the runtime
/// package — in the wheel and in the lend alike.
pub const BUNDLED_SLANG_COMPILER_DIRECTORY_NAME: &str = "_slang_compiler";

/// The Slang release the bundled compiler directory carries.
pub const BUNDLED_SLANG_COMPILER_VERSION: &str =
    streamlib_slang_shader_compiler::SLANG_COMPILER_RELEASE;

pub use streamlib_slang_shader_compiler::{
    SLANG_COMPILER_LIBRARY_FILE_NAME, SLANG_SPIRV_OPTIMIZER_LIBRARY_FILE_NAME,
};

/// Every file `scripts/stage_slang_compiler_libraries.sh` writes into the
/// bundled Slang compiler directory.
pub const BUNDLED_SLANG_COMPILER_FILE_NAMES: [&str; 2] = [
    SLANG_COMPILER_LIBRARY_FILE_NAME,
    SLANG_SPIRV_OPTIMIZER_LIBRARY_FILE_NAME,
];

/// The directory name of a macOS app bundle's `Contents/`.
pub const APP_BUNDLE_CONTENTS_DIRECTORY_NAME: &str = "Contents";

/// The directory name of a macOS app bundle's executables, inside `Contents/`.
pub const APP_BUNDLE_EXECUTABLE_DIRECTORY_NAME: &str = "MacOS";

/// The lend directory, relative to a macOS app bundle's `Contents/`.
pub const LEND_DIRECTORY_RELATIVE_TO_THE_APP_BUNDLE_CONTENTS: &str = "Resources/lend";

/// The directory holding every Mach-O of the lent `tatolab/runtime/`, at its
/// path below that package, relative to a macOS app bundle's `Contents/`.
/// Code signing admits no Mach-O under `Resources/`, so the lend links to these.
pub const LENT_RUNTIME_PACKAGE_MACH_O_DIRECTORY_RELATIVE_TO_THE_APP_BUNDLE_CONTENTS: &str =
    "Frameworks/tatolab-runtime";

/// The lend of the runtime unit rooted at `runtime_unit_root`.
pub fn lend_directory_in_the_runtime_unit(runtime_unit_root: &Path) -> PathBuf {
    runtime_unit_root.join(LEND_DIRECTORY_RELATIVE_TO_THE_RUNTIME_UNIT_ROOT)
}

/// The browser host's app bundle in its directory on macOS, where CEF finds
/// its framework and helpers inside the bundle.
pub const BROWSER_HOST_APP_BUNDLE_DIRECTORY_NAME: &str = "tatolab-browser-host.app";

/// The browser host's directory beside the lend at `lend_directory`, or `None`
/// for a lend at the filesystem root.
pub fn browser_host_directory_beside_the_lend(lend_directory: &Path) -> Option<PathBuf> {
    Some(lend_directory.parent()?.join(BROWSER_HOST_DIRECTORY_NAME))
}

/// The directory beside the lend that holds the macOS Camera Extension behind
/// the virtual camera; the app moves it into its runtime helper's
/// `Contents/Library/SystemExtensions/`, the one place macOS activates it from.
pub const CAMERA_EXTENSION_DIRECTORY_NAME: &str = "camera-extension";

/// The Camera Extension's bundle identifier, prefixed by the runtime helper's
/// `com.tatolab.runtime` as macOS requires of a system extension.
pub const CAMERA_EXTENSION_BUNDLE_IDENTIFIER: &str = "com.tatolab.runtime.camera";

/// The Camera Extension's bundle in its directory.
pub const CAMERA_EXTENSION_BUNDLE_DIRECTORY_NAME: &str =
    "com.tatolab.runtime.camera.systemextension";

/// The Camera Extension's directory beside the lend at `lend_directory`, or
/// `None` for a lend at the filesystem root.
pub fn camera_extension_directory_beside_the_lend(lend_directory: &Path) -> Option<PathBuf> {
    Some(
        lend_directory
            .parent()?
            .join(CAMERA_EXTENSION_DIRECTORY_NAME),
    )
}

/// The directory beside the lend that holds the first-party packages the
/// runtime unit carries, `tatolab-sdk` and the core modules, one wheel
/// each, installed into every project's `.venv`.
pub const FIRST_PARTY_MODULES_DIRECTORY_NAME: &str = "imports";

/// The first-party modules directory beside the lend at `lend_directory`, or
/// `None` for a lend at the filesystem root.
pub fn first_party_modules_directory_beside_the_lend(lend_directory: &Path) -> Option<PathBuf> {
    Some(
        lend_directory
            .parent()?
            .join(FIRST_PARTY_MODULES_DIRECTORY_NAME),
    )
}

/// The directory beside the lend that holds `@tatolab/runtime-client`, the TypeScript client
/// of the control API the runtime unit serves, at the unit's own contract version.
pub const RUNTIME_CLIENT_PACKAGE_DIRECTORY_NAME: &str = "runtime-client";

/// The TypeScript client package's directory beside the lend at `lend_directory`, or `None`
/// for a lend at the filesystem root.
pub fn runtime_client_package_directory_beside_the_lend(lend_directory: &Path) -> Option<PathBuf> {
    Some(
        lend_directory
            .parent()?
            .join(RUNTIME_CLIENT_PACKAGE_DIRECTORY_NAME),
    )
}

/// The directory beside the lend that holds the extension SDK's kit: the declarations, strict
/// options and rules a project's views and controls are checked against, as data. A Tato Studio
/// places the kit its own SDK build wrote, so its runtime checks against what that Studio draws
/// with.
pub const EXTENSION_SDK_KIT_DIRECTORY_NAME: &str = "extension-sdk";

/// The extension SDK kit's directory beside the lend at `lend_directory`, or `None` for a lend
/// at the filesystem root: `lib/tatolab/extension-sdk/` in a runtime unit, and
/// `Contents/Resources/extension-sdk/` in a macOS app bundle.
pub fn extension_sdk_kit_directory_beside_the_lend(lend_directory: &Path) -> Option<PathBuf> {
    Some(
        lend_directory
            .parent()?
            .join(EXTENSION_SDK_KIT_DIRECTORY_NAME),
    )
}

/// The directory beside the lend that holds the third-party wheels the core
/// modules require, for the unit's own platform, which every project's sync
/// finds through its `.tatolab/carried-wheels` link before any index.
pub const CARRIED_WHEELS_DIRECTORY_NAME: &str = "carried-wheels";

/// The carried wheels directory beside the lend at `lend_directory`, or
/// `None` for a lend at the filesystem root.
pub fn carried_wheels_directory_beside_the_lend(lend_directory: &Path) -> Option<PathBuf> {
    Some(lend_directory.parent()?.join(CARRIED_WHEELS_DIRECTORY_NAME))
}

/// The directory beside the lend that holds the sample projects the runtime unit
/// carries, one project directory each, which a new project can be created from.
pub const SAMPLE_PROJECTS_DIRECTORY_NAME: &str = "samples";

/// The sample projects directory beside the lend at `lend_directory`, or `None`
/// for a lend at the filesystem root.
pub fn sample_projects_directory_beside_the_lend(lend_directory: &Path) -> Option<PathBuf> {
    Some(
        lend_directory
            .parent()?
            .join(SAMPLE_PROJECTS_DIRECTORY_NAME),
    )
}

/// The directory beside the lend that holds the core projects the runtime unit carries,
/// one project directory each, which every project resolves as an import without a copy.
pub const CORE_PROJECTS_DIRECTORY_NAME: &str = "core-projects";

/// The folder of the Core Nodes project inside [`CORE_PROJECTS_DIRECTORY_NAME`].
pub const CORE_NODES_PROJECT_DIRECTORY_NAME: &str = "tatolab-core-nodes";

/// The Core Nodes project directory beside the lend at `lend_directory`, or `None` for a lend
/// at the filesystem root.
pub fn core_nodes_project_directory_beside_the_lend(lend_directory: &Path) -> Option<PathBuf> {
    Some(
        lend_directory
            .parent()?
            .join(CORE_PROJECTS_DIRECTORY_NAME)
            .join(CORE_NODES_PROJECT_DIRECTORY_NAME),
    )
}

/// The directory beside the lend that holds the CPython build the unit carries,
/// at `<build>/<archive file name>`: the layout uv reads from a
/// `UV_PYTHON_INSTALL_MIRROR`.
pub const CARRIED_PYTHON_DOWNLOADS_DIRECTORY_NAME: &str = "python-downloads";

/// The carried Python downloads directory beside the lend at `lend_directory`,
/// or `None` for a lend at the filesystem root.
pub fn carried_python_downloads_directory_beside_the_lend(
    lend_directory: &Path,
) -> Option<PathBuf> {
    Some(
        lend_directory
            .parent()?
            .join(CARRIED_PYTHON_DOWNLOADS_DIRECTORY_NAME),
    )
}

/// The file in the carried Python downloads directory that names the carried CPython build and
/// its sha256 to uv as `UV_PYTHON_DOWNLOADS_JSON_URL`. uv checks every Python download against
/// a sha256, a mirrored one included, and the macOS unit's archive is re-signed after its pin.
pub const CARRIED_PYTHON_DOWNLOADS_METADATA_FILE_NAME: &str = "uv-python-downloads.json";

/// The uv download metadata file in `carried_python_downloads_directory`.
pub fn carried_python_downloads_metadata_file_in(
    carried_python_downloads_directory: &Path,
) -> PathBuf {
    carried_python_downloads_directory.join(CARRIED_PYTHON_DOWNLOADS_METADATA_FILE_NAME)
}

/// The browser host's executable beside the lend at `lend_directory`, or `None`
/// for a lend at the filesystem root: in its directory on Linux, inside its
/// app bundle there on macOS.
pub fn browser_host_executable_beside_the_lend(lend_directory: &Path) -> Option<PathBuf> {
    let browser_host_directory = browser_host_directory_beside_the_lend(lend_directory)?;
    if cfg!(target_os = "macos") {
        return Some(
            browser_host_directory
                .join(BROWSER_HOST_APP_BUNDLE_DIRECTORY_NAME)
                .join("Contents/MacOS")
                .join(BROWSER_HOST_EXECUTABLE_FILE_NAME),
        );
    }
    Some(browser_host_directory.join(BROWSER_HOST_EXECUTABLE_FILE_NAME))
}

/// The browser host's app bundle, relative to the `Contents/` of the macOS app
/// bundle that carries the runtime unit. Code signing admits no code under
/// `Resources/`, where that bundle's lend sits, so the host is nested code in
/// `Frameworks/` instead of beside the lend.
pub const BROWSER_HOST_APP_BUNDLE_RELATIVE_TO_THE_APP_BUNDLE_CONTENTS: &str =
    "Frameworks/tatolab-browser-host.app";

/// The browser host's executable for the lend at `lend_directory`: inside the
/// macOS app bundle whose lend it is, in that bundle's
/// [`BROWSER_HOST_APP_BUNDLE_RELATIVE_TO_THE_APP_BUNDLE_CONTENTS`]; in a runtime
/// unit, beside the lend. `None` for a lend at the filesystem root.
pub fn browser_host_executable_for_the_lend(lend_directory: &Path) -> Option<PathBuf> {
    if cfg!(target_os = "macos")
        && let Some(app_bundle_contents_directory) = lend_directory.parent().and_then(Path::parent)
        && app_bundle_contents_directory.file_name()? == APP_BUNDLE_CONTENTS_DIRECTORY_NAME
        && lend_directory
            == lend_directory_in_the_app_bundle_contents(app_bundle_contents_directory)
    {
        return Some(
            app_bundle_contents_directory
                .join(BROWSER_HOST_APP_BUNDLE_RELATIVE_TO_THE_APP_BUNDLE_CONTENTS)
                .join("Contents")
                .join(APP_BUNDLE_EXECUTABLE_DIRECTORY_NAME)
                .join(BROWSER_HOST_EXECUTABLE_FILE_NAME),
        );
    }
    browser_host_executable_beside_the_lend(lend_directory)
}

/// The bundled Vulkan driver directory in the lend at `lend_directory`.
pub fn bundled_vulkan_driver_directory_in_the_lend(lend_directory: &Path) -> PathBuf {
    lend_directory
        .join(LENT_RUNTIME_PACKAGE_RELATIVE_TO_THE_LEND)
        .join(BUNDLED_VULKAN_DRIVER_DIRECTORY_NAME)
}

/// The bundled Slang compiler directory in the lend at `lend_directory`.
pub fn bundled_slang_compiler_directory_in_the_lend(lend_directory: &Path) -> PathBuf {
    lend_directory
        .join(LENT_RUNTIME_PACKAGE_RELATIVE_TO_THE_LEND)
        .join(BUNDLED_SLANG_COMPILER_DIRECTORY_NAME)
}

/// The bundled Visual C++ runtime's directory in the lend at `lend_directory`,
/// which only a Windows lend holds.
pub fn bundled_visual_cpp_runtime_directory_in_the_lend(lend_directory: &Path) -> PathBuf {
    lend_directory
        .join(LENT_RUNTIME_PACKAGE_RELATIVE_TO_THE_LEND)
        .join(BUNDLED_VISUAL_CPP_RUNTIME_DIRECTORY_NAME)
}

/// The app bundle's `Contents/` when `executable_directory` is its
/// `Contents/MacOS`, else `None`.
pub fn app_bundle_contents_directory_holding_the_executable_directory(
    executable_directory: &Path,
) -> Option<&Path> {
    if executable_directory.file_name()? != APP_BUNDLE_EXECUTABLE_DIRECTORY_NAME {
        return None;
    }
    let app_bundle_contents_directory = executable_directory.parent()?;
    (app_bundle_contents_directory.file_name()? == APP_BUNDLE_CONTENTS_DIRECTORY_NAME)
        .then_some(app_bundle_contents_directory)
}

/// The lend of the app bundle whose `Contents/` is `app_bundle_contents_directory`.
pub fn lend_directory_in_the_app_bundle_contents(app_bundle_contents_directory: &Path) -> PathBuf {
    app_bundle_contents_directory.join(LEND_DIRECTORY_RELATIVE_TO_THE_APP_BUNDLE_CONTENTS)
}

/// The bundled Vulkan driver directory among the lent runtime package's
/// Mach-Os in the app bundle whose `Contents/` is
/// `app_bundle_contents_directory`.
pub fn bundled_vulkan_driver_directory_in_the_app_bundle_contents(
    app_bundle_contents_directory: &Path,
) -> PathBuf {
    app_bundle_contents_directory
        .join(LENT_RUNTIME_PACKAGE_MACH_O_DIRECTORY_RELATIVE_TO_THE_APP_BUNDLE_CONTENTS)
        .join(BUNDLED_VULKAN_DRIVER_DIRECTORY_NAME)
}

/// The bundled Slang compiler directory among the lent runtime package's
/// Mach-Os in the app bundle whose `Contents/` is
/// `app_bundle_contents_directory`.
pub fn bundled_slang_compiler_directory_in_the_app_bundle_contents(
    app_bundle_contents_directory: &Path,
) -> PathBuf {
    app_bundle_contents_directory
        .join(LENT_RUNTIME_PACKAGE_MACH_O_DIRECTORY_RELATIVE_TO_THE_APP_BUNDLE_CONTENTS)
        .join(BUNDLED_SLANG_COMPILER_DIRECTORY_NAME)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn the_macos_unit_carries_the_loader_moltenvk_and_its_manifest() {
        assert_eq!(
            BUNDLED_VULKAN_DRIVER_FILE_NAMES,
            [
                "libvulkan.1.dylib",
                "libMoltenVK.dylib",
                "MoltenVK_icd.json"
            ]
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_linux_unit_carries_the_loader_lavapipe_and_its_manifest() {
        assert_eq!(
            BUNDLED_VULKAN_DRIVER_FILE_NAMES,
            ["libvulkan.so.1", "libvulkan_lvp.so", "lvp_icd.x86_64.json"]
        );
    }

    /// Slang's Windows release leaves its version out of the optimizer's name.
    #[cfg(not(windows))]
    #[test]
    fn the_bundled_optimizer_file_name_names_the_bundled_slang_version() {
        assert!(
            SLANG_SPIRV_OPTIMIZER_LIBRARY_FILE_NAME
                .contains(&format!("-{BUNDLED_SLANG_COMPILER_VERSION}.")),
            "Slang loads its optimizer by a versioned name, so the two must move together"
        );
    }

    #[test]
    fn the_slang_compiler_sits_beside_the_vulkan_driver_in_the_lend() {
        let lend_directory = lend_directory_in_the_runtime_unit(Path::new("/opt/tatolab"));
        assert_eq!(
            bundled_slang_compiler_directory_in_the_lend(&lend_directory).parent(),
            bundled_vulkan_driver_directory_in_the_lend(&lend_directory).parent()
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_browser_host_sits_in_its_own_directory_beside_the_lend() {
        assert_eq!(
            browser_host_executable_beside_the_lend(&lend_directory_in_the_runtime_unit(
                Path::new("/opt/tatolab")
            )),
            Some(PathBuf::from(
                "/opt/tatolab/lib/tatolab/browser-host/tatolab-browser-host"
            ))
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_lend_shaped_like_an_app_bundles_finds_the_browser_host_beside_it_on_linux() {
        let lend_directory = lend_directory_in_the_app_bundle_contents(Path::new(
            "/opt/Tatolab Runtime.app/Contents",
        ));
        assert_eq!(
            browser_host_executable_for_the_lend(&lend_directory),
            browser_host_executable_beside_the_lend(&lend_directory)
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_app_bundles_lend_finds_the_browser_host_in_its_frameworks() {
        assert_eq!(
            browser_host_executable_for_the_lend(&lend_directory_in_the_app_bundle_contents(
                Path::new(
                    "/Applications/Tato Studio.app/Contents/Helpers/Tatolab Runtime.app/Contents"
                )
            )),
            Some(PathBuf::from(
                "/Applications/Tato Studio.app/Contents/Helpers/Tatolab Runtime.app/Contents/\
                 Frameworks/tatolab-browser-host.app/Contents/MacOS/tatolab-browser-host"
            ))
        );
    }

    #[test]
    fn a_runtime_units_lend_finds_the_browser_host_beside_it() {
        let lend_directory = lend_directory_in_the_runtime_unit(Path::new("/opt/tatolab"));
        assert_eq!(
            browser_host_executable_for_the_lend(&lend_directory),
            browser_host_executable_beside_the_lend(&lend_directory)
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_browser_host_sits_in_its_app_bundle_beside_the_lend() {
        assert_eq!(
            browser_host_executable_beside_the_lend(&lend_directory_in_the_runtime_unit(
                Path::new("/opt/tatolab")
            )),
            Some(PathBuf::from(
                "/opt/tatolab/lib/tatolab/browser-host/tatolab-browser-host.app/Contents/MacOS/\
                 tatolab-browser-host"
            ))
        );
    }
}
