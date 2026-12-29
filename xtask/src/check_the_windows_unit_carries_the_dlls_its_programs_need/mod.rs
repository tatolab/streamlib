// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Refuses a Windows runtime unit holding a program that needs a DLL neither the unit nor
//! Windows supplies, such as Visual C++'s runtime, which a machine without Visual Studio may
//! lack. Every `.exe`, `.dll` and `.pyd` in the unit is read, those inside its wheels included,
//! for the DLLs it is linked to and those it loads on first use. The wheels a release publishes
//! for its modules are held to the same.

use anyhow::{Context, Result, ensure};
use object::LittleEndian;
use object::pe::{IMAGE_NT_OPTIONAL_HDR32_MAGIC, ImageNtHeaders32, ImageNtHeaders64};
use object::read::pe::{ImageNtHeaders, PeFile, optional_header_magic};
use std::collections::BTreeSet;
use std::io::Read;
use std::path::Path;

/// The file name endings of a file Windows runs or loads.
const PROGRAM_FILE_NAME_ENDINGS: [&str; 3] = [".exe", ".dll", ".pyd"];

/// The DLLs the carried CPython loads before any extension module, so one may need them.
const DLLS_THE_CARRIED_PYTHON_SUPPLIES: [&str; 4] = [
    "python3.dll",
    "python312.dll",
    "vcruntime140.dll",
    "vcruntime140_1.dll",
];

/// The modules a package tries to load and does without, each by a part of its path, and the DLL
/// it is for: numba's thread pool over Intel's TBB, beside which numba has two others.
const OPTIONAL_MODULES_AND_THE_DLL_EACH_IS_FOR: [(&str, &str); 1] =
    [("/numba/np/ufunc/tbbpool.", "tbb12.dll")];

/// The folders of a wheel whose programs nothing in Tatolab starts, though they need Visual C++'s
/// runtime beside them: OpenColorIO's command line tools.
const FOLDERS_OF_PROGRAMS_NOTHING_STARTS: [&str; 1] = ["PyOpenColorIO/bin/"];

/// The start of the name of each API set, which Windows maps to a DLL of its own.
const WINDOWS_API_SET_PREFIXES: [&str; 2] = ["api-ms-win-", "ext-ms-win-"];

/// The DLLs of Windows 10 and 11 that a program of the unit may need. An N edition has Media
/// Foundation's only with the Media Feature Pack.
const DLLS_WINDOWS_SUPPLIES: [&str; 73] = [
    "advapi32.dll",
    "avicap32.dll",
    "avrt.dll",
    "bcrypt.dll",
    "bcryptprimitives.dll",
    "bthprops.cpl",
    "cfgmgr32.dll",
    "combase.dll",
    "comctl32.dll",
    "comdlg32.dll",
    "credui.dll",
    "crypt32.dll",
    "cryptbase.dll",
    "cryptui.dll",
    "d3d11.dll",
    "d3d12.dll",
    "d3dcompiler_47.dll",
    "dbghelp.dll",
    "dcomp.dll",
    "dhcpcsvc.dll",
    "dnsapi.dll",
    "dwmapi.dll",
    "dwrite.dll",
    "dxgi.dll",
    "esent.dll",
    "gdi32.dll",
    "hid.dll",
    "imm32.dll",
    "iphlpapi.dll",
    "kernel32.dll",
    "mf.dll",
    "mfplat.dll",
    "mfreadwrite.dll",
    "mmdevapi.dll",
    "msimg32.dll",
    "msvcrt.dll",
    "mswsock.dll",
    "ncrypt.dll",
    "ndfapi.dll",
    "netapi32.dll",
    "normaliz.dll",
    "ntdll.dll",
    "ole32.dll",
    "oleacc.dll",
    "oleaut32.dll",
    "opengl32.dll",
    "pdh.dll",
    "powrprof.dll",
    "propsys.dll",
    "psapi.dll",
    "rpcrt4.dll",
    "secur32.dll",
    "setupapi.dll",
    "shell32.dll",
    "shlwapi.dll",
    "synchronization.dll",
    "tbs.dll",
    "ucrtbase.dll",
    "uiautomationcore.dll",
    "urlmon.dll",
    "user32.dll",
    "userenv.dll",
    "uxtheme.dll",
    "version.dll",
    "wevtapi.dll",
    "winhttp.dll",
    "wininet.dll",
    "winmm.dll",
    "winspool.drv",
    "wintrust.dll",
    "winusb.dll",
    "ws2_32.dll",
    "wtsapi32.dll",
];

/// One file of the unit that Windows runs or loads, and what it needs.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ProgramOfTheUnit {
    /// The program's path in the unit, and in its wheel.
    path: String,
    /// The lowercase names of the DLLs it needs.
    dlls_it_needs: BTreeSet<String>,
    /// The lowercase names of the files of the unit that Windows finds when it loads the program.
    files_windows_finds_for_it: BTreeSet<String>,
    /// Whether the carried CPython is what loads it.
    is_loaded_by_python: bool,
}

impl ProgramOfTheUnit {
    /// The DLLs it needs that neither the unit nor Windows supplies.
    fn dlls_nothing_supplies(&self) -> Vec<&str> {
        self.dlls_it_needs
            .iter()
            .map(String::as_str)
            .filter(|dll| {
                !self.files_windows_finds_for_it.contains(*dll)
                    && !DLLS_WINDOWS_SUPPLIES.contains(dll)
                    && !WINDOWS_API_SET_PREFIXES
                        .iter()
                        .any(|prefix| dll.starts_with(prefix))
                    && !(self.is_loaded_by_python && DLLS_THE_CARRIED_PYTHON_SUPPLIES.contains(dll))
                    && !OPTIONAL_MODULES_AND_THE_DLL_EACH_IS_FOR
                        .iter()
                        .any(|(module, its_dll)| self.path.contains(module) && its_dll == dll)
            })
            .collect()
    }
}

/// Refuse the unit at `runtime_unit_root` where a program in it needs a DLL neither the unit nor
/// Windows supplies, naming each program and DLL. A program that Python loads also finds the DLLs in
/// `visual_cpp_runtime_directory`.
pub fn run(runtime_unit_root: &Path, visual_cpp_runtime_directory: &Path) -> Result<()> {
    check_the_programs_in(
        runtime_unit_root,
        &file_names_in(visual_cpp_runtime_directory)?,
    )
}

/// Refuse the module wheels in `wheels_directory` where an extension module needs a DLL that its
/// wheel, the carried CPython and Windows do not supply, naming each module and DLL.
pub fn run_over_module_wheels(wheels_directory: &Path) -> Result<()> {
    check_the_programs_in(wheels_directory, &BTreeSet::new())
}

fn check_the_programs_in(root: &Path, visual_cpp_runtime: &BTreeSet<String>) -> Result<()> {
    let mut programs = every_program_in(root)?;
    ensure!(
        !programs.is_empty(),
        "{} holds no program to check",
        root.display()
    );
    for program in programs.iter_mut().filter(|it| it.is_loaded_by_python) {
        program
            .files_windows_finds_for_it
            .extend(visual_cpp_runtime.iter().cloned());
    }
    refuse_a_program_needing_a_dll_nothing_supplies(&programs)?;
    tracing::info!(
        "each of the {} programs in {} needs only the DLLs beside it and Windows' own",
        programs.len(),
        root.display()
    );
    Ok(())
}

fn refuse_a_program_needing_a_dll_nothing_supplies(programs: &[ProgramOfTheUnit]) -> Result<()> {
    let refusals: Vec<String> = programs
        .iter()
        .filter_map(|program| {
            let missing = program.dlls_nothing_supplies();
            (!missing.is_empty())
                .then(|| format!("  {} needs {}", program.path, missing.join(", ")))
        })
        .collect();
    ensure!(
        refusals.is_empty(),
        "these programs would not run on a machine without Visual Studio: nothing beside them nor \
         Windows supplies these DLLs:\n{}",
        refusals.join("\n")
    );
    Ok(())
}

fn is_a_program(lowercase_file_name: &str) -> bool {
    PROGRAM_FILE_NAME_ENDINGS
        .iter()
        .any(|ending| lowercase_file_name.ends_with(ending))
}

/// Every program in the unit's folders and in the wheels it carries.
fn every_program_in(runtime_unit_root: &Path) -> Result<Vec<ProgramOfTheUnit>> {
    let mut programs = Vec::new();
    for entry in walkdir::WalkDir::new(runtime_unit_root).sort_by_file_name() {
        let entry = entry
            .with_context(|| format!("walking the unit at {}", runtime_unit_root.display()))?;
        if !entry.file_type().is_file() {
            continue;
        }
        let file_name = entry.file_name().to_string_lossy().to_lowercase();
        let path = entry
            .path()
            .strip_prefix(runtime_unit_root)
            .unwrap_or(entry.path())
            .display()
            .to_string();
        if file_name.ends_with(".whl") {
            programs.extend(every_program_in_the_wheel(entry.path(), &path)?);
        } else if is_a_program(&file_name) {
            let contents = std::fs::read(entry.path())
                .with_context(|| format!("reading {}", entry.path().display()))?;
            programs.push(ProgramOfTheUnit {
                dlls_it_needs: dlls_a_program_needs(&contents)
                    .with_context(|| format!("reading what {path} needs"))?,
                files_windows_finds_for_it: file_names_in(
                    entry.path().parent().unwrap_or(runtime_unit_root),
                )?,
                is_loaded_by_python: file_name.ends_with(".pyd"),
                path,
            });
        }
    }
    Ok(programs)
}

/// Every program in the wheel at `wheel` that something may start or load.
///
/// A package adds the folders of its own wheel to the DLL search, so Windows finds every file of
/// the wheel for each.
fn every_program_in_the_wheel(
    wheel: &Path,
    wheel_path_in_the_unit: &str,
) -> Result<Vec<ProgramOfTheUnit>> {
    let wheel_file =
        std::fs::File::open(wheel).with_context(|| format!("opening {}", wheel.display()))?;
    let mut wheel_archive = zip::ZipArchive::new(wheel_file)
        .with_context(|| format!("reading {} as a zip", wheel.display()))?;
    let file_name_of = |member: &str| member.rsplit('/').next().unwrap_or_default().to_lowercase();
    let member_names: Vec<String> = wheel_archive.file_names().map(str::to_owned).collect();
    let files_windows_finds_for_it: BTreeSet<String> = member_names
        .iter()
        .map(|member| file_name_of(member))
        .collect();
    let mut programs = Vec::new();
    for member_name in member_names.iter().filter(|member| {
        is_a_program(&file_name_of(member))
            && !FOLDERS_OF_PROGRAMS_NOTHING_STARTS
                .iter()
                .any(|folder| member.starts_with(folder))
    }) {
        let path = format!("{wheel_path_in_the_unit}/{member_name}");
        let mut contents = Vec::new();
        wheel_archive
            .by_name(member_name)
            .with_context(|| format!("finding {path}"))?
            .read_to_end(&mut contents)
            .with_context(|| format!("unpacking {path}"))?;
        programs.push(ProgramOfTheUnit {
            dlls_it_needs: dlls_a_program_needs(&contents)
                .with_context(|| format!("reading what {path} needs"))?,
            files_windows_finds_for_it: files_windows_finds_for_it.clone(),
            is_loaded_by_python: !file_name_of(member_name).ends_with(".exe"),
            path,
        });
    }
    Ok(programs)
}

fn file_names_in(directory: &Path) -> Result<BTreeSet<String>> {
    std::fs::read_dir(directory)
        .with_context(|| format!("listing {}", directory.display()))?
        .map(|entry| {
            let entry = entry.with_context(|| format!("listing {}", directory.display()))?;
            Ok(entry.file_name().to_string_lossy().to_lowercase())
        })
        .collect()
}

/// The lowercase names of the DLLs the program whose bytes are `contents` is linked to, and of
/// those it loads on first use.
fn dlls_a_program_needs(contents: &[u8]) -> Result<BTreeSet<String>> {
    match optional_header_magic(contents).context("this is no Windows program")? {
        IMAGE_NT_OPTIONAL_HDR32_MAGIC => dlls_a_program_of::<ImageNtHeaders32>(contents),
        _ => dlls_a_program_of::<ImageNtHeaders64>(contents),
    }
}

fn dlls_a_program_of<Headers: ImageNtHeaders>(contents: &[u8]) -> Result<BTreeSet<String>> {
    let program = PeFile::<Headers>::parse(contents).context("this is no whole Windows program")?;
    let sections = program.section_table();
    let directories = program.data_directories();
    let lowercase = |name: &[u8]| String::from_utf8_lossy(name).to_lowercase();
    let mut dlls = BTreeSet::new();
    if let Some(imports) = directories.import_table(contents, &sections)? {
        let mut descriptors = imports.descriptors()?;
        while let Some(descriptor) = descriptors.next()? {
            dlls.insert(lowercase(imports.name(descriptor.name.get(LittleEndian))?));
        }
    }
    if let Some(imports) = directories.delay_load_import_table(contents, &sections)? {
        let mut descriptors = imports.descriptors()?;
        while let Some(descriptor) = descriptors.next()? {
            let name_address = descriptor.dll_name_rva.get(LittleEndian);
            dlls.insert(lowercase(imports.name(name_address)?));
        }
    }
    Ok(dlls)
}

#[cfg(test)]
mod tests;
