// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Where the Vulkan loader library is looked for — one list for the engine's
//! device and a helper process's consumer device.

use crate::runtime_unit_layout::{
    BUNDLED_VULKAN_DRIVER_DIRECTORY_NAME, VERSIONED_VULKAN_LOADER_LIBRARY_FILE_NAME,
    bundled_vulkan_driver_directory_in_the_lend, lend_directory_in_the_runtime_unit,
};
#[cfg(target_os = "macos")]
use crate::runtime_unit_layout::{
    app_bundle_contents_directory_holding_the_executable_directory,
    bundled_vulkan_driver_directory_in_the_app_bundle_contents,
};
use vulkanalia::loader::{LIBRARY, LibloadingLoader};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows::path_of_the_image_this_code_is_in;

/// Dynamic libraries the Vulkan loader may live in, in the order they are tried.
///
/// On Linux the loaders the runtime unit carries come first and vulkanalia's own
/// [`LIBRARY`] name last: a distribution's loader can predate the
/// `VK_ADD_DRIVER_FILES` that names the bundled driver (Vulkan-Loader 1.3.207),
/// and opening it would hide that driver, while any current loader still finds
/// the host's own drivers and layers. On macOS [`LIBRARY`] is first, so a host
/// that already resolves it loads exactly that. Apple needs more: dyld's default
/// search path does not include Homebrew's prefix on Apple Silicon, so a bare
/// `libvulkan.dylib` resolves nothing on a stock machine even with the loader
/// installed. `VULKAN_SDK` is the LunarG SDK's own variable, read to honor that
/// convention rather than as a StreamLib dial — there is no setting for which
/// loader to use, and the order is fixed.
///
/// On Windows the runtime unit's loaders come first too, then the
/// `vulkan-1.dll` a GPU driver installs.
///
/// The runtime unit carries its own loader on macOS and Linux — what every
/// Linux machine opens, and a Mac without a loader of its own: beside the
/// wheel's `_engine`, in the lend a binary linking the engine finds relative
/// to its own directory, or, on macOS, in the `Frameworks/` of the app bundle
/// whose `Contents/MacOS` holds that binary. The Homebrew prefixes after it are macOS developer-machine
/// fallbacks, and a package manager must never appear in anything a user reads.
pub(crate) fn vulkan_loader_library_candidate_paths() -> Vec<std::ffi::OsString> {
    platform_vulkan_loader_library_candidate_paths(
        directory_of_the_image_this_code_is_in().as_deref(),
    )
}

#[cfg(target_os = "macos")]
fn platform_vulkan_loader_library_candidate_paths(
    directory_of_the_image: Option<&std::path::Path>,
) -> Vec<std::ffi::OsString> {
    let mut candidate_paths: Vec<std::ffi::OsString> = vec![LIBRARY.into()];
    candidate_paths.extend(
        macos_vulkan_loader_library_candidate_paths_for_the_image_in(directory_of_the_image),
    );
    candidate_paths
}

#[cfg(target_os = "linux")]
fn platform_vulkan_loader_library_candidate_paths(
    directory_of_the_image: Option<&std::path::Path>,
) -> Vec<std::ffi::OsString> {
    linux_vulkan_loader_library_candidate_paths_for_the_image_in(directory_of_the_image)
}

/// The loaders the runtime unit carries, then the one a GPU driver installs.
#[cfg(windows)]
fn platform_vulkan_loader_library_candidate_paths(
    directory_of_the_image: Option<&std::path::Path>,
) -> Vec<std::ffi::OsString> {
    let mut candidate_paths: Vec<std::ffi::OsString> = directory_of_the_image
        .map(vulkan_loader_libraries_the_runtime_unit_carries_for_the_image_in)
        .unwrap_or_default();
    candidate_paths.push(LIBRARY.into());
    candidate_paths
}

/// The macOS-only tail of the search list, for code in an image whose
/// directory is `directory_of_the_image`: the versioned soname, a LunarG SDK
/// root if one is exported, the loader the wheel carries, the loader the lend
/// beside a binary's directory carries, the loader the app bundle holding the
/// image carries, and the two prefixes dyld does not search itself.
#[cfg(target_os = "macos")]
fn macos_vulkan_loader_library_candidate_paths_for_the_image_in(
    directory_of_the_image: Option<&std::path::Path>,
) -> Vec<std::ffi::OsString> {
    let mut candidate_paths: Vec<std::ffi::OsString> =
        vec![VERSIONED_VULKAN_LOADER_LIBRARY_FILE_NAME.into()];
    if let Some(sdk_root) = std::env::var_os("VULKAN_SDK") {
        let mut sdk_library_path = std::path::PathBuf::from(sdk_root);
        sdk_library_path.push("lib");
        sdk_library_path.push(LIBRARY);
        candidate_paths.push(sdk_library_path.into_os_string());
    }
    if let Some(directory_of_the_image) = directory_of_the_image {
        candidate_paths.extend(
            vulkan_loader_libraries_the_runtime_unit_carries_for_the_image_in(
                directory_of_the_image,
            ),
        );
        if let Some(app_bundle_loader_path) =
            vulkan_loader_library_in_the_app_bundle_holding_the_image_directory(
                directory_of_the_image,
            )
        {
            candidate_paths.push(app_bundle_loader_path.into_os_string());
        }
    }
    candidate_paths.push("/opt/homebrew/lib/libvulkan.dylib".into());
    candidate_paths.push("/usr/local/lib/libvulkan.dylib".into());
    candidate_paths
}

/// The Linux-only tail of the search list, for code in an image whose
/// directory is `directory_of_the_image`: the loader the wheel carries, then
/// the loader the lend beside a binary's directory carries. The bare name
/// before it is already the versioned soname, and the dynamic linker's own
/// search covers every prefix a distribution installs a loader to.
#[cfg(target_os = "linux")]
fn linux_vulkan_loader_library_candidate_paths_for_the_image_in(
    directory_of_the_image: Option<&std::path::Path>,
) -> Vec<std::ffi::OsString> {
    let mut candidate_paths: Vec<std::ffi::OsString> = directory_of_the_image
        .map(vulkan_loader_libraries_the_runtime_unit_carries_for_the_image_in)
        .unwrap_or_default();
    candidate_paths.push(LIBRARY.into());
    candidate_paths
}

/// The loader beside the image whose directory is `directory_of_the_image`,
/// then the loader the lend beside that directory carries.
fn vulkan_loader_libraries_the_runtime_unit_carries_for_the_image_in(
    directory_of_the_image: &std::path::Path,
) -> Vec<std::ffi::OsString> {
    let mut candidate_paths: Vec<std::ffi::OsString> =
        vec![vulkan_loader_library_bundled_beside_the_image_in(directory_of_the_image).into()];
    if let Some(lent_loader_path) =
        vulkan_loader_library_in_the_lend_beside_the_binary_directory(directory_of_the_image)
    {
        candidate_paths.push(lent_loader_path.into_os_string());
    }
    candidate_paths
}

/// The loader the wheel carries, beside the image whose directory is
/// `directory_of_the_image`.
///
/// A path with a slash, so dlopen takes it verbatim and no `@rpath`, install
/// name or library search path is consulted.
fn vulkan_loader_library_bundled_beside_the_image_in(
    directory_of_the_image: &std::path::Path,
) -> std::path::PathBuf {
    directory_of_the_image
        .join(BUNDLED_VULKAN_DRIVER_DIRECTORY_NAME)
        .join(VERSIONED_VULKAN_LOADER_LIBRARY_FILE_NAME)
}

/// The loader the lend carries, for an image in a runtime unit's `bin/` — the
/// runtime unit `tatolabd` finds its lend in. `None` for an image at the
/// filesystem root.
fn vulkan_loader_library_in_the_lend_beside_the_binary_directory(
    directory_of_the_image: &std::path::Path,
) -> Option<std::path::PathBuf> {
    let runtime_unit_root = directory_of_the_image.parent()?;
    Some(
        bundled_vulkan_driver_directory_in_the_lend(&lend_directory_in_the_runtime_unit(
            runtime_unit_root,
        ))
        .join(VERSIONED_VULKAN_LOADER_LIBRARY_FILE_NAME),
    )
}

/// The loader the macOS app bundle carries among its `Frameworks/`, for an
/// image in that bundle's `Contents/MacOS` — the bundle `tatolabd` finds its
/// lend in. `None` for an image anywhere else.
#[cfg(target_os = "macos")]
fn vulkan_loader_library_in_the_app_bundle_holding_the_image_directory(
    directory_of_the_image: &std::path::Path,
) -> Option<std::path::PathBuf> {
    app_bundle_contents_directory_holding_the_executable_directory(directory_of_the_image).map(
        |app_bundle_contents_directory| {
            bundled_vulkan_driver_directory_in_the_app_bundle_contents(
                app_bundle_contents_directory,
            )
            .join(VERSIONED_VULKAN_LOADER_LIBRARY_FILE_NAME)
        },
    )
}

/// The canonical directory of the image this code was linked into — the
/// wheel's `_engine`, or a binary that links the engine statically. `None`
/// only if the dynamic linker cannot name the image.
///
/// Canonical because `tatolabd` finds its lend from its own canonical path: a
/// `tatolabd` started through a symlink must find the lent loader in the same
/// runtime unit. A path that cannot be canonicalized is taken as given.
pub(crate) fn directory_of_the_image_this_code_is_in() -> Option<std::path::PathBuf> {
    let image_path = path_of_the_image_this_code_is_in()?;
    let canonical_image_path = std::fs::canonicalize(&image_path).unwrap_or(image_path);
    canonical_image_path
        .parent()
        .map(std::path::Path::to_path_buf)
}

/// The path dyld names the image containing this function by.
#[cfg(target_os = "macos")]
fn path_of_the_image_this_code_is_in() -> Option<std::path::PathBuf> {
    image_containing_the_address(path_of_the_image_this_code_is_in as *const libc::c_void)
        .map(|image| image.path_as_the_dynamic_linker_names_it)
}

/// The path of the image containing this function: the one the dynamic
/// linker opened it by, or `/proc/self/exe` for the main executable.
///
/// glibc's `dladdr` names the main executable by its `argv[0]`, which may be
/// relative to a directory the process has since left, or a bare name `PATH`
/// resolved; only the kernel's own link names the file.
#[cfg(target_os = "linux")]
fn path_of_the_image_this_code_is_in() -> Option<std::path::PathBuf> {
    let image =
        image_containing_the_address(path_of_the_image_this_code_is_in as *const libc::c_void)?;
    if load_base_of_the_main_executable() == Some(image.load_base) {
        return std::env::current_exe().ok();
    }
    Some(image.path_as_the_dynamic_linker_names_it)
}

/// Where the main executable is mapped, found through the program headers the
/// kernel names in every process's auxiliary vector.
#[cfg(target_os = "linux")]
fn load_base_of_the_main_executable() -> Option<usize> {
    // SAFETY: `getauxval` only reads the process's auxiliary vector.
    let main_executable_program_headers = unsafe { libc::getauxval(libc::AT_PHDR) };
    if main_executable_program_headers == 0 {
        return None;
    }
    image_containing_the_address(main_executable_program_headers as *const libc::c_void)
        .map(|image| image.load_base)
}

/// The loaded image `dladdr` reports as containing an address.
#[cfg(unix)]
struct LoadedImageContainingAnAddress {
    path_as_the_dynamic_linker_names_it: std::path::PathBuf,
    #[cfg(target_os = "linux")]
    load_base: usize,
}

/// The loaded image containing `address`, or `None` if `dladdr` names none.
#[cfg(unix)]
fn image_containing_the_address(
    address: *const libc::c_void,
) -> Option<LoadedImageContainingAnAddress> {
    use std::os::unix::ffi::OsStrExt;

    // SAFETY: `Dl_info` is plain C data; all-zero is a valid value to overwrite.
    let mut image_containing_the_address: libc::Dl_info = unsafe { std::mem::zeroed() };
    // SAFETY: `dladdr` only reads the address it is given and writes the struct
    // it is handed, which outlives the call.
    let dladdr_named_the_image_containing_the_address =
        unsafe { libc::dladdr(address, &mut image_containing_the_address) };
    if dladdr_named_the_image_containing_the_address == 0
        || image_containing_the_address.dli_fname.is_null()
    {
        return None;
    }
    // SAFETY: `dli_fname` is a NUL-terminated path the dynamic linker owns for
    // as long as the image stays loaded; it is copied before this returns.
    let image_path_bytes =
        unsafe { std::ffi::CStr::from_ptr(image_containing_the_address.dli_fname) }.to_bytes();
    Some(LoadedImageContainingAnAddress {
        path_as_the_dynamic_linker_names_it: std::path::PathBuf::from(std::ffi::OsStr::from_bytes(
            image_path_bytes,
        )),
        #[cfg(target_os = "linux")]
        load_base: image_containing_the_address.dli_fbase as usize,
    })
}

/// No Vulkan loader library opened: why each candidate on the search list
/// refused, one `path: reason` line apiece.
#[derive(Debug)]
pub struct VulkanLoaderLibraryNotFound {
    refusal_per_candidate: Vec<String>,
}

impl std::fmt::Display for VulkanLoaderLibraryNotFound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "  {}", self.refusal_per_candidate.join("\n  "))
    }
}

/// Open the first Vulkan loader library that dlopens, or say where it looked.
pub fn open_the_first_vulkan_loader_library_that_opens()
-> std::result::Result<LibloadingLoader, VulkanLoaderLibraryNotFound> {
    let mut refusal_per_candidate: Vec<String> = Vec::new();
    for candidate_path in vulkan_loader_library_candidate_paths() {
        // SAFETY: loading the Vulkan loader runs only its own initializers.
        match unsafe { LibloadingLoader::new(&candidate_path) } {
            Ok(loader) => {
                tracing::info!(
                    vulkan_loader_library = %candidate_path.to_string_lossy(),
                    "Vulkan loader library opened"
                );
                return Ok(loader);
            }
            Err(open_failure) => refusal_per_candidate.push(format!(
                "{}: {open_failure}",
                candidate_path.to_string_lossy()
            )),
        }
    }
    Err(VulkanLoaderLibraryNotFound {
        refusal_per_candidate,
    })
}

#[cfg(test)]
mod tests;
