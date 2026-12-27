// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

#![allow(clippy::disallowed_macros)] // build.rs uses println! for `cargo:` directives

//! Builds rive-runtime at a pinned revision with rive-runtime's own build
//! script, in one premake workspace with this wheel's C++ bridge, and links
//! the static libraries it produces.
//!
//! A checkout named by `TATOLAB_RIVE_RUNTIME_DIRECTORY` is used as it is;
//! otherwise the pinned revision is fetched into `OUT_DIR`. The build needs
//! `git`, `ninja`, `clang`, `make`, `python3`, `glslangValidator`,
//! `spirv-opt` on `PATH`; on Linux also `nm`, `objcopy` and libuuid's
//! headers for rive-runtime's premake, on macOS Xcode's Metal Toolchain
//! (`xcodebuild -downloadComponent MetalToolchain`), with which rive-runtime's
//! build compiles its Metal shaders on a Mac, and on Windows Git for Windows'
//! `bash`, `unzip`, LLVM's `llvm-ar`, `llvm-nm` and `llvm-objcopy` beside its
//! `clang`, and a Windows SDK, whose `fxc` compiles rive-runtime's Direct3D shaders.

use std::path::{Path, PathBuf};
use std::process::Command;

const RIVE_RUNTIME_REPOSITORY: &str = "https://github.com/rive-app/rive-runtime";
const RIVE_RUNTIME_REVISION: &str = "788f82c2a11d16fa7a4af865ff383a87e976c4ab";
const RIVE_RUNTIME_DIRECTORY_ENVIRONMENT_VARIABLE: &str = "TATOLAB_RIVE_RUNTIME_DIRECTORY";

/// `build_rive.sh` arguments: a release build of the runtime with text and
/// layout, the Vulkan renderer only, and without LTO so the system linker
/// reads the objects.
const RIVE_BUILD_ARGUMENTS: [&str; 7] = [
    "ninja",
    "release",
    "--with_vulkan",
    "--no_gl",
    "--with_rive_text",
    "--with_rive_layout",
    "--no-lto",
];

/// The argument that makes the objects position-independent for a cdylib,
/// which every Windows object is and clang refuses to be told.
const RIVE_POSITION_INDEPENDENT_BUILD_ARGUMENT: &str = "--with-pic";

/// The longest `OUT_DIR` whose build stays inside the 259 characters Windows
/// lets a path have: the longest file rive-runtime's build writes, the unoptimized
/// SPIR-V of one of its shaders, is 146 characters further down, and neither
/// the shader compiler nor git's own repositories take a longer path.
const LONGEST_WINDOWS_OUT_DIR: usize = 259 - 146;

const RIVE_RENDERER_LIBRARY_NAME: &str = "rive_pls_renderer";
const BRIDGE_LIBRARY_NAME: &str = "tatolab_rive_external_renderer_bridge";
const RIVE_RENDERER_VMA_SYMBOL_PREFIX: &str = "tatolab_rive_";

/// The system frameworks rive-runtime's libraries call into on macOS: its
/// text shapes with Core Text and its image decoders read through ImageIO.
const RIVE_RUNTIME_MACOS_FRAMEWORKS: [&str; 4] =
    ["CoreFoundation", "CoreGraphics", "CoreText", "ImageIO"];

const BRIDGE_SOURCES: [&str; 3] = [
    "native/premake5.lua",
    "native/tatolab_rive_external_renderer_bridge.cpp",
    "native/tatolab_rive_external_renderer_bridge.h",
];

fn main() {
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").expect("cargo sets CARGO_CFG_TARGET_OS");
    let target_platform = match target_os.as_str() {
        "linux" => TargetPlatform::Linux,
        "macos" => TargetPlatform::MacOs,
        "windows" => TargetPlatform::Windows,
        _ => return,
    };
    println!("cargo:rerun-if-env-changed={RIVE_RUNTIME_DIRECTORY_ENVIRONMENT_VARIABLE}");
    for bridge_source in BRIDGE_SOURCES {
        println!("cargo:rerun-if-changed={bridge_source}");
    }
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("cargo sets OUT_DIR"));
    if let TargetPlatform::Windows = target_platform {
        let out_dir_length = out_dir.as_os_str().len();
        assert!(
            out_dir_length <= LONGEST_WINDOWS_OUT_DIR,
            "{} is {out_dir_length} characters long, and rive-runtime builds on Windows under at \
             most {LONGEST_WINDOWS_OUT_DIR}: set CARGO_TARGET_DIR to a shorter directory",
            out_dir.display()
        );
    }
    let rive_runtime_directory = match std::env::var_os(RIVE_RUNTIME_DIRECTORY_ENVIRONMENT_VARIABLE)
    {
        Some(named_checkout) => {
            let named_checkout = PathBuf::from(named_checkout);
            stage_the_license_of_a_named_checkout(&named_checkout, &out_dir.join("rive-runtime"));
            named_checkout
        }
        None => {
            fetch_the_pinned_rive_runtime_revision(&out_dir.join("rive-runtime"), target_platform)
        }
    };

    let bridge_workspace = out_dir.join("rive-bridge-workspace");
    std::fs::create_dir_all(&bridge_workspace).expect("the bridge workspace is created");
    let manifest_directory =
        PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR"));
    for bridge_source in BRIDGE_SOURCES {
        let source = manifest_directory.join(bridge_source);
        let file_name = source.file_name().expect("each bridge source names a file");
        std::fs::copy(&source, bridge_workspace.join(file_name))
            .unwrap_or_else(|copy_failure| panic!("copying {}: {copy_failure}", source.display()));
    }

    let relative_build_output = "out/release";
    let build_output = bridge_workspace.join(relative_build_output);
    let build_arguments: Vec<&str> = RIVE_BUILD_ARGUMENTS
        .into_iter()
        .chain(target_platform.position_independent_build_argument())
        .collect();
    remove_a_build_output_made_with_other_arguments(
        &build_output,
        &build_arguments,
        &bridge_workspace.join("build_arguments_of_the_output.txt"),
    );
    let mut build_rive = target_platform.command_that_runs_a_script_of_rive_runtime(
        &rive_runtime_directory.join("build/build_rive.sh"),
    );
    let status = target_platform
        .let_git_write_long_paths(&mut build_rive)
        .args(&build_arguments)
        .current_dir(&bridge_workspace)
        .env(
            RIVE_RUNTIME_DIRECTORY_ENVIRONMENT_VARIABLE,
            &rive_runtime_directory,
        )
        .env("RIVE_OUT", relative_build_output)
        .status()
        .expect("rive-runtime's build/build_rive.sh runs");
    assert!(status.success(), "rive-runtime's build failed: {status}");

    if target_platform.the_consumer_rhi_links_vma() {
        give_the_rive_renderer_its_own_vma_symbols(
            &build_output
                .join(target_platform.static_library_file_name(RIVE_RENDERER_LIBRARY_NAME)),
            target_platform,
        );
    }
    link_every_static_library_in(&build_output, target_platform);
}

/// Remove a `build_output` that `build_rive.sh` made with other arguments, in
/// name or in order, since it refuses to build over one; `record` holds the
/// arguments of the output beside it.
fn remove_a_build_output_made_with_other_arguments(
    build_output: &Path,
    build_arguments: &[&str],
    record: &Path,
) {
    let build_arguments = build_arguments.join(" ");
    if std::fs::read_to_string(record).is_ok_and(|recorded| recorded == build_arguments) {
        return;
    }
    if build_output.exists() {
        std::fs::remove_dir_all(build_output).unwrap_or_else(|removal_failure| {
            panic!("removing {}: {removal_failure}", build_output.display())
        });
    }
    std::fs::write(record, build_arguments)
        .unwrap_or_else(|write_failure| panic!("writing {}: {write_failure}", record.display()));
}

/// The platforms rive-runtime's Vulkan renderer is built for; on macOS it
/// draws through MoltenVK.
#[derive(Clone, Copy)]
enum TargetPlatform {
    Linux,
    MacOs,
    Windows,
}

impl TargetPlatform {
    fn static_library_file_name(self, library_name: &str) -> String {
        match self {
            TargetPlatform::Linux | TargetPlatform::MacOs => format!("lib{library_name}.a"),
            TargetPlatform::Windows => format!("{library_name}.lib"),
        }
    }

    fn is_a_static_library(self, path: &Path) -> bool {
        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        match self {
            TargetPlatform::Linux | TargetPlatform::MacOs => {
                file_name.starts_with("lib") && file_name.ends_with(".a")
            }
            TargetPlatform::Windows => file_name.ends_with(".lib"),
        }
    }

    fn symbol_lister_and_symbol_renamer(self) -> (&'static str, &'static str) {
        match self {
            TargetPlatform::Linux | TargetPlatform::MacOs => ("nm", "objcopy"),
            TargetPlatform::Windows => ("llvm-nm", "llvm-objcopy"),
        }
    }

    fn position_independent_build_argument(self) -> Option<&'static str> {
        match self {
            TargetPlatform::Linux | TargetPlatform::MacOs => {
                Some(RIVE_POSITION_INDEPENDENT_BUILD_ARGUMENT)
            }
            TargetPlatform::Windows => None,
        }
    }

    fn the_consumer_rhi_links_vma(self) -> bool {
        match self {
            TargetPlatform::Linux | TargetPlatform::Windows => true,
            TargetPlatform::MacOs => false,
        }
    }

    /// Let every `git` that `command` runs write paths longer than Windows' 260
    /// characters, keeping the configuration the environment already gives git.
    fn let_git_write_long_paths(self, command: &mut Command) -> &mut Command {
        match self {
            TargetPlatform::Linux | TargetPlatform::MacOs => command,
            TargetPlatform::Windows => {
                let settings_already_given = std::env::var("GIT_CONFIG_COUNT")
                    .ok()
                    .and_then(|count| count.parse::<usize>().ok())
                    .unwrap_or_default();
                command
                    .env("GIT_CONFIG_COUNT", (settings_already_given + 1).to_string())
                    .env(
                        format!("GIT_CONFIG_KEY_{settings_already_given}"),
                        "core.longpaths",
                    )
                    .env(format!("GIT_CONFIG_VALUE_{settings_already_given}"), "true")
            }
        }
    }

    fn command_that_runs_a_script_of_rive_runtime(self, script: &Path) -> Command {
        match self {
            TargetPlatform::Linux | TargetPlatform::MacOs => Command::new(script),
            TargetPlatform::Windows => {
                let mut bash = Command::new(the_bash_git_for_windows_installs());
                // The script takes its own directory's name with `dirname`,
                // which reads no backslash.
                bash.arg(script.to_string_lossy().replace('\\', "/"));
                bash.env("PATH", path_with_the_windows_sdks_shader_compiler());
                bash
            }
        }
    }
}

/// Git for Windows' own `bash`: a plain `bash` names the Linux subsystem's.
fn the_bash_git_for_windows_installs() -> PathBuf {
    let answered = Command::new("git")
        .arg("--exec-path")
        .output()
        .expect("git runs");
    assert!(
        answered.status.success(),
        "git --exec-path failed: {}",
        String::from_utf8_lossy(&answered.stderr)
    );
    let exec_path = String::from_utf8_lossy(&answered.stdout).trim().to_owned();
    Path::new(&exec_path)
        .ancestors()
        .map(|directory| directory.join("bin").join("bash.exe"))
        .find(|bash| bash.is_file())
        .unwrap_or_else(|| {
            panic!(
                "no bin\\bash.exe above {exec_path}: rive-runtime's build needs the bash Git for \
                 Windows installs"
            )
        })
}

/// This build's `PATH` with the newest Windows SDK's `fxc.exe` on it, which
/// only a Visual Studio prompt puts there.
fn path_with_the_windows_sdks_shader_compiler() -> std::ffi::OsString {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let windows_sdk_programs = PathBuf::from(
        std::env::var_os("ProgramFiles(x86)").unwrap_or_else(|| r"C:\Program Files (x86)".into()),
    )
    .join(r"Windows Kits\10\bin");
    let newest_shader_compiler_directory = std::fs::read_dir(&windows_sdk_programs)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok().map(|entry| entry.path().join("x64")))
        .filter(|directory| directory.join("fxc.exe").is_file())
        .max();
    let directories = std::env::split_paths(&path).chain(newest_shader_compiler_directory);
    std::env::join_paths(directories).expect("each directory of PATH joins it again")
}

/// Rename every VMA symbol in the Rive renderer's archive, definitions and
/// references alike, so its VMA (built with `VMA_DYNAMIC_VULKAN_FUNCTIONS=1`,
/// which rive-runtime's allocator setup relies on) never resolves to the
/// consumer RHI's VMA (built with it off) in this one shared library.
/// Idempotent: a symbol already carrying the prefix is left alone.
fn give_the_rive_renderer_its_own_vma_symbols(
    renderer_static_library: &Path,
    target_platform: TargetPlatform,
) {
    let (symbol_lister, symbol_renamer) = target_platform.symbol_lister_and_symbol_renamer();
    let symbol_listing = Command::new(symbol_lister)
        .args(["--format=posix", "--no-sort"])
        .arg(renderer_static_library)
        .output()
        .unwrap_or_else(|failure| panic!("{symbol_lister} runs: {failure}"));
    assert!(
        symbol_listing.status.success(),
        "{symbol_lister} failed on {}: {}",
        renderer_static_library.display(),
        String::from_utf8_lossy(&symbol_listing.stderr)
    );
    let mut vma_symbols: Vec<&str> = std::str::from_utf8(&symbol_listing.stdout)
        .expect("the symbols are listed as UTF-8")
        .lines()
        .filter(|line| !line.ends_with(':'))
        .filter_map(|line| line.split_whitespace().next())
        .filter(|symbol| {
            !symbol.starts_with(RIVE_RENDERER_VMA_SYMBOL_PREFIX)
                && (symbol.contains("vma") || symbol.contains("Vma") || symbol.contains("VMA"))
        })
        .collect();
    vma_symbols.sort_unstable();
    vma_symbols.dedup();
    if vma_symbols.is_empty() {
        return;
    }
    let symbol_renames: String = vma_symbols
        .iter()
        .map(|symbol| format!("{symbol} {RIVE_RENDERER_VMA_SYMBOL_PREFIX}{symbol}\n"))
        .collect();
    let symbol_renames_file = renderer_static_library.with_extension("vma-symbol-renames");
    std::fs::write(&symbol_renames_file, symbol_renames)
        .expect("the VMA symbol renames are written");
    let status = Command::new(symbol_renamer)
        .arg(format!("--redefine-syms={}", symbol_renames_file.display()))
        .arg(renderer_static_library)
        .status()
        .unwrap_or_else(|failure| panic!("{symbol_renamer} runs: {failure}"));
    assert!(
        status.success(),
        "{symbol_renamer} could not rename the VMA symbols of {}: {status}",
        renderer_static_library.display()
    );
}

/// Copy a named checkout's `LICENSE` to where a fetched checkout keeps it,
/// so the notices appendix is copied from one location either way.
fn stage_the_license_of_a_named_checkout(named_checkout: &Path, staged_license_directory: &Path) {
    std::fs::create_dir_all(staged_license_directory)
        .expect("the staged rive-runtime license directory is created");
    let license = named_checkout.join("LICENSE");
    std::fs::copy(&license, staged_license_directory.join("LICENSE"))
        .unwrap_or_else(|copy_failure| panic!("copying {}: {copy_failure}", license.display()));
}

fn fetch_the_pinned_rive_runtime_revision(
    checkout: &Path,
    target_platform: TargetPlatform,
) -> PathBuf {
    let revision_marker = checkout.join(".tatolab-rive-runtime-revision");
    if std::fs::read_to_string(&revision_marker).ok().as_deref() == Some(RIVE_RUNTIME_REVISION) {
        return checkout.to_path_buf();
    }
    let _ = std::fs::remove_dir_all(checkout);
    std::fs::create_dir_all(checkout).expect("the rive-runtime checkout directory is created");
    for git_arguments in [
        vec!["init", "--quiet"],
        vec!["remote", "add", "origin", RIVE_RUNTIME_REPOSITORY],
        vec![
            "fetch",
            "--quiet",
            "--depth",
            "1",
            "origin",
            RIVE_RUNTIME_REVISION,
        ],
        vec!["checkout", "--quiet", "FETCH_HEAD"],
    ] {
        let status = target_platform
            .let_git_write_long_paths(&mut Command::new("git"))
            .args(&git_arguments)
            .current_dir(checkout)
            .status()
            .expect("git runs");
        assert!(
            status.success(),
            "git {} failed in {}: {status}",
            git_arguments.join(" "),
            checkout.display()
        );
    }
    std::fs::write(&revision_marker, RIVE_RUNTIME_REVISION)
        .expect("the revision marker is written");
    checkout.to_path_buf()
}

/// Link every static library the build wrote, in an order that does not matter
/// (as one group on Linux; the linkers of macOS and Windows resolve across
/// archives on their own), then the C++ standard library they need, which on
/// Windows the objects name themselves.
fn link_every_static_library_in(build_output: &Path, target_platform: TargetPlatform) {
    let mut static_libraries: Vec<PathBuf> = std::fs::read_dir(build_output)
        .unwrap_or_else(|read_failure| panic!("reading {}: {read_failure}", build_output.display()))
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| target_platform.is_a_static_library(path))
        .collect();
    static_libraries.sort();
    let bridge_library = target_platform.static_library_file_name(BRIDGE_LIBRARY_NAME);
    assert!(
        static_libraries
            .iter()
            .any(|path| path.ends_with(&bridge_library)),
        "rive-runtime's build wrote no bridge library into {}",
        build_output.display()
    );
    if let TargetPlatform::Linux = target_platform {
        println!("cargo:rustc-link-arg=-Wl,--start-group");
    }
    for static_library in &static_libraries {
        println!("cargo:rustc-link-arg={}", static_library.display());
    }
    match target_platform {
        TargetPlatform::Linux => {
            println!("cargo:rustc-link-arg=-Wl,--end-group");
            println!("cargo:rustc-link-lib=dylib=stdc++");
        }
        TargetPlatform::MacOs => {
            println!("cargo:rustc-link-lib=dylib=c++");
            for framework in RIVE_RUNTIME_MACOS_FRAMEWORKS {
                println!("cargo:rustc-link-lib=framework={framework}");
            }
        }
        TargetPlatform::Windows => {}
    }
}
