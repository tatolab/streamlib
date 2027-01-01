// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Every workspace crate compiles and lints for Windows, but those
//! `lint-exceptions/not-working-on-windows-yet.txt` names. On Windows this is the real compile;
//! anywhere else a stand-in takes the place of the C and C++ compiler, so only the Rust is proven.

use anyhow::{Context, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

#[cfg(test)]
mod tests;

const GATE_NAME: &str = "check-workspace-compiles-for-windows";

/// The file naming each crate Windows does not fully run yet.
const NOT_WORKING_ON_WINDOWS_YET_FILE_WORKSPACE_PATH: &str =
    "lint-exceptions/not-working-on-windows-yet.txt";

const WINDOWS_TARGET: &str = "x86_64-pc-windows-msvc";

const STAND_IN_MSVC_COMPILER_WORKSPACE_PATH: &str =
    "xtask/src/check_workspace_compiles_for_windows/stand_in_msvc_compiler.sh";

const PYTHON_VERSION_THE_RUNTIME_CARRIES: &str = "3.12";

/// The vendored crates, compiled where a first-party crate links them and never linted, as on
/// every platform.
const VENDORED_CRATES_NEVER_LINTED: &[&str] = &[
    "tatolab-vulkanalia",
    "tatolab-vulkanalia-sys",
    "tatolab-vulkanalia-vma",
];

/// How far a crate the list names is from working on Windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum WindowsShortfall {
    CompilesWithPartsLeftOut,
    /// Its library and binaries compile, with parts left out, and its tests do not.
    TestsDoNotCompile,
    DoesNotCompile,
}

impl WindowsShortfall {
    fn parse(word: &str) -> Option<Self> {
        match word {
            "compiles-with-parts-left-out" => Some(Self::CompilesWithPartsLeftOut),
            "tests-do-not-compile" => Some(Self::TestsDoNotCompile),
            "does-not-compile" => Some(Self::DoesNotCompile),
            _ => None,
        }
    }
}

type WindowsShortfallByCrateName = BTreeMap<String, WindowsShortfall>;

/// A workspace crate, with the crates only its tests, examples and benches link on Windows.
#[derive(Debug)]
struct WorkspaceCrate {
    name: String,
    dev_dependency_names: BTreeSet<String>,
}

/// Hold the list to the workspace and, when `compared_ref` is given, to the list at that commit;
/// then compile and lint every crate it does not say fails to compile.
pub fn run(workspace_root: &Path, compared_ref: Option<&str>) -> Result<()> {
    let list_text = std::fs::read_to_string(
        workspace_root.join(NOT_WORKING_ON_WINDOWS_YET_FILE_WORKSPACE_PATH),
    )
    .with_context(|| format!("reading {NOT_WORKING_ON_WINDOWS_YET_FILE_WORKSPACE_PATH}"))?;
    let shortfalls = parse_the_list(&list_text)?;
    if let Some(compared_ref) = compared_ref
        && let Some(earlier_list_text) = the_list_at(workspace_root, compared_ref)?
    {
        refuse_a_list_that_grew(&parse_the_list(&earlier_list_text)?, &shortfalls)?;
    }
    let workspace_crates = workspace_crates_in(
        &crate::run_cargo_metadata_resolve_document_for_target(workspace_root, WINDOWS_TARGET)?,
    )?;
    refuse_an_entry_naming_no_workspace_crate(&shortfalls, &workspace_crates)?;

    let crates_compiled = crates_that_must_compile(&workspace_crates, &shortfalls);
    clippy_for_windows(
        workspace_root,
        &crates_compiled,
        &["--lib", "--bins"],
        &["-D", "warnings"],
    )?;
    clippy_for_windows(
        workspace_root,
        &crates_whose_tests_must_compile(&crates_compiled, &shortfalls),
        &["--tests", "--examples", "--benches"],
        &["-A", "clippy::disallowed_macros", "-D", "warnings"],
    )?;
    tracing::info!(
        "{GATE_NAME}: {} crates compile for Windows and {} do not yet",
        crates_compiled.len(),
        shortfalls
            .values()
            .filter(|shortfall| **shortfall == WindowsShortfall::DoesNotCompile)
            .count(),
    );
    Ok(())
}

fn parse_the_list(list_text: &str) -> Result<WindowsShortfallByCrateName> {
    let mut shortfalls = WindowsShortfallByCrateName::new();
    for line in list_text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
    {
        let mut words = line.splitn(3, ' ');
        let entry = (
            words.next(),
            words.next().and_then(WindowsShortfall::parse),
            words
                .next()
                .filter(|what_is_missing| !what_is_missing.trim().is_empty()),
        );
        let (Some(crate_name), Some(shortfall), Some(_what_is_missing)) = entry else {
            anyhow::bail!(
                "{NOT_WORKING_ON_WINDOWS_YET_FILE_WORKSPACE_PATH}: `{line}` is not `<crate> \
                 <does-not-compile | tests-do-not-compile | compiles-with-parts-left-out> \
                 <what Windows is missing>`"
            );
        };
        anyhow::ensure!(
            shortfalls
                .insert(crate_name.to_owned(), shortfall)
                .is_none(),
            "{NOT_WORKING_ON_WINDOWS_YET_FILE_WORKSPACE_PATH} names {crate_name} twice"
        );
    }
    Ok(shortfalls)
}

/// The list as `compared_ref` holds it, or `None` when it holds none.
fn the_list_at(workspace_root: &Path, compared_ref: &str) -> Result<Option<String>> {
    let git = |arguments: &[&str]| {
        Command::new("git")
            .args(arguments)
            .current_dir(workspace_root)
            .output()
            .context("running git")
    };
    let commit = git(&[
        "rev-parse",
        "--verify",
        "-q",
        &format!("{compared_ref}^{{commit}}"),
    ])?;
    anyhow::ensure!(
        commit.status.success(),
        "{compared_ref} is not a commit to compare {NOT_WORKING_ON_WINDOWS_YET_FILE_WORKSPACE_PATH} to"
    );
    let path_at_the_commit = git(&[
        "ls-tree",
        "--name-only",
        compared_ref,
        "--",
        NOT_WORKING_ON_WINDOWS_YET_FILE_WORKSPACE_PATH,
    ])?;
    if path_at_the_commit.status.success() && path_at_the_commit.stdout.is_empty() {
        return Ok(None);
    }
    let list = git(&[
        "show",
        &format!("{compared_ref}:{NOT_WORKING_ON_WINDOWS_YET_FILE_WORKSPACE_PATH}"),
    ])?;
    anyhow::ensure!(
        list.status.success(),
        "reading {NOT_WORKING_ON_WINDOWS_YET_FILE_WORKSPACE_PATH} at {compared_ref}: {}",
        String::from_utf8_lossy(&list.stderr).trim()
    );
    Ok(Some(String::from_utf8(list.stdout)?))
}

fn refuse_a_list_that_grew(
    earlier: &WindowsShortfallByCrateName,
    current: &WindowsShortfallByCrateName,
) -> Result<()> {
    let grown: Vec<&str> = current
        .iter()
        .filter(|(crate_name, shortfall)| {
            earlier
                .get(*crate_name)
                .is_none_or(|earlier_shortfall| earlier_shortfall < shortfall)
        })
        .map(|(crate_name, _)| crate_name.as_str())
        .collect();
    anyhow::ensure!(
        grown.is_empty(),
        "{NOT_WORKING_ON_WINDOWS_YET_FILE_WORKSPACE_PATH} may only shrink, and it grew by: {}. \
         Make the crate work on Windows instead",
        grown.join(", ")
    );
    Ok(())
}

fn refuse_an_entry_naming_no_workspace_crate(
    shortfalls: &WindowsShortfallByCrateName,
    workspace_crates: &[WorkspaceCrate],
) -> Result<()> {
    let unknown: Vec<&str> = shortfalls
        .keys()
        .map(String::as_str)
        .filter(|listed| !workspace_crates.iter().any(|member| member.name == *listed))
        .collect();
    anyhow::ensure!(
        unknown.is_empty(),
        "{NOT_WORKING_ON_WINDOWS_YET_FILE_WORKSPACE_PATH} names crates the workspace does not \
         hold: {}",
        unknown.join(", ")
    );
    Ok(())
}

fn crates_that_must_compile<'a>(
    workspace_crates: &'a [WorkspaceCrate],
    shortfalls: &WindowsShortfallByCrateName,
) -> Vec<&'a WorkspaceCrate> {
    workspace_crates
        .iter()
        .filter(|member| {
            shortfalls.get(&member.name) != Some(&WindowsShortfall::DoesNotCompile)
                && !VENDORED_CRATES_NEVER_LINTED.contains(&member.name.as_str())
        })
        .collect()
}

/// The tests of a crate that link one that does not compile wait for it.
fn crates_whose_tests_must_compile<'a>(
    crates_compiled: &[&'a WorkspaceCrate],
    shortfalls: &WindowsShortfallByCrateName,
) -> Vec<&'a WorkspaceCrate> {
    crates_compiled
        .iter()
        .copied()
        .filter(|member| {
            shortfalls.get(&member.name) != Some(&WindowsShortfall::TestsDoNotCompile)
                && !member.dev_dependency_names.iter().any(|dependency_name| {
                    shortfalls.get(dependency_name) == Some(&WindowsShortfall::DoesNotCompile)
                })
        })
        .collect()
}

/// The workspace's crates in a `cargo metadata` document filtered to one platform.
fn workspace_crates_in(metadata: &serde_json::Value) -> Result<Vec<WorkspaceCrate>> {
    let array_at = |pointer: &str| {
        metadata
            .pointer(pointer)
            .and_then(serde_json::Value::as_array)
            .with_context(|| format!("cargo metadata has no {pointer}"))
    };
    let name_by_package_id: BTreeMap<&str, &str> = array_at("/packages")?
        .iter()
        .filter_map(|package| Some((package["id"].as_str()?, package["name"].as_str()?)))
        .collect();
    let workspace_member_ids: BTreeSet<&str> = array_at("/workspace_members")?
        .iter()
        .filter_map(serde_json::Value::as_str)
        .collect();

    array_at("/resolve/nodes")?
        .iter()
        .filter(|node| {
            node["id"]
                .as_str()
                .is_some_and(|id| workspace_member_ids.contains(id))
        })
        .map(|node| {
            let name_of = |package_id: &serde_json::Value| {
                package_id
                    .as_str()
                    .and_then(|id| name_by_package_id.get(id))
                    .map(|name| (*name).to_owned())
            };
            let is_a_dev_dependency = |dependency: &&serde_json::Value| {
                dependency["dep_kinds"]
                    .as_array()
                    .is_some_and(|kinds| kinds.iter().any(|kind| kind["kind"] == "dev"))
            };
            Ok(WorkspaceCrate {
                name: name_of(&node["id"]).context("a workspace member has no package")?,
                dev_dependency_names: node["deps"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(is_a_dev_dependency)
                    .filter_map(|dependency| name_of(&dependency["pkg"]))
                    .collect(),
            })
        })
        .collect()
}

fn clippy_for_windows(
    workspace_root: &Path,
    crates: &[&WorkspaceCrate],
    target_selection: &[&str],
    lint_levels: &[&str],
) -> Result<()> {
    let mut clippy = Command::new("cargo");
    clippy
        .args(["clippy", "--locked", "--keep-going", "--no-deps"])
        .args(["--target", WINDOWS_TARGET])
        .args(target_selection)
        .args(crates.iter().flat_map(|member| ["-p", &member.name]))
        .arg("--")
        .args(lint_levels)
        .current_dir(workspace_root);
    if cfg!(not(windows)) {
        let stand_in_compiler = workspace_root.join(STAND_IN_MSVC_COMPILER_WORKSPACE_PATH);
        for tool in ["CC", "CXX", "AR"] {
            clippy.env(
                format!("{tool}_{}", WINDOWS_TARGET.replace('-', "_")),
                &stand_in_compiler,
            );
        }
        // pyo3 asks the Python it finds for its version, and a cross compile has none to ask.
        clippy.env(
            "PYO3_CROSS_PYTHON_VERSION",
            PYTHON_VERSION_THE_RUNTIME_CARRIES,
        );
    }
    let exit_status = clippy.status().context("running cargo clippy")?;
    anyhow::ensure!(
        exit_status.success(),
        "{GATE_NAME}: a crate does not compile or lint for Windows ({})",
        target_selection.join(" ")
    );
    Ok(())
}
