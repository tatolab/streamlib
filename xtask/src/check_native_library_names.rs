// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Keeps each Python package's native library name its own.
//!
//! Cargo writes a cdylib to its target directory under the library's name
//! alone. Two packages of one name built into one target directory overwrite
//! each other's library, and maturin then packs whichever was built last: the
//! package imports the other's module, or none.

use anyhow::{Context, Result};
use std::collections::BTreeMap;
use std::path::Path;

const GATE_NAME: &str = "check-native-library-names";

/// The manifests this gate read, and what it refused in them.
#[derive(Debug, Default)]
pub struct NativeLibraryNameScan {
    pub cdylib_manifests_scanned: usize,
    pub violations: Vec<String>,
}

/// One crate's manifest as the gate reads it.
#[derive(Debug, Clone)]
pub struct CrateManifest {
    pub manifest_path: String,
    pub cargo_toml: String,
    /// The text of the `pyproject.toml` beside it, where one is.
    pub pyproject_toml: Option<String>,
}

/// Run the gate over every crate that builds a cdylib.
pub fn run(workspace_root: &Path) -> Result<()> {
    let mut manifests = Vec::new();
    for manifest_path in crate::list_repository_files_under(workspace_root, ".")? {
        let Some(crate_folder) = manifest_path.strip_suffix("Cargo.toml") else {
            continue;
        };
        if !(crate_folder.is_empty() || crate_folder.ends_with('/'))
            || crate_folder.starts_with("vendor/")
        {
            continue;
        }
        let read = |path: &str| {
            std::fs::read_to_string(workspace_root.join(path))
                .with_context(|| format!("read {path}"))
        };
        let pyproject_path = format!("{crate_folder}pyproject.toml");
        let pyproject = workspace_root
            .join(&pyproject_path)
            .is_file()
            .then(|| read(&pyproject_path))
            .transpose()?;
        manifests.push(CrateManifest {
            cargo_toml: read(&manifest_path)?,
            pyproject_toml: pyproject,
            manifest_path,
        });
    }
    let scan = scan(&manifests)?;
    crate::ensure_source_walking_gate_read_source(
        GATE_NAME,
        "the repository",
        scan.cdylib_manifests_scanned,
        "two packages to build one native library name",
    )?;
    anyhow::ensure!(
        scan.violations.is_empty(),
        "{GATE_NAME} found {} violation(s):\n{}",
        scan.violations.len(),
        scan.violations.join("\n"),
    );
    tracing::info!(
        "{GATE_NAME}: {} native libraries, each of a name of its own",
        scan.cdylib_manifests_scanned
    );
    Ok(())
}

/// Every cdylib among `manifests` whose name another has, or whose Python module is not
/// imported by that name.
pub fn scan(manifests: &[CrateManifest]) -> Result<NativeLibraryNameScan> {
    let mut scan = NativeLibraryNameScan::default();
    let mut manifests_by_library_name: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for CrateManifest {
        manifest_path,
        cargo_toml,
        pyproject_toml,
    } in manifests
    {
        let manifest: toml::Value =
            toml::from_str(cargo_toml).with_context(|| format!("parse {manifest_path}"))?;
        let Some(library_name) = cdylib_name_of(&manifest) else {
            continue;
        };
        scan.cdylib_manifests_scanned += 1;
        if let Some(pyproject) = pyproject_toml {
            let pyproject: toml::Value = toml::from_str(pyproject)
                .with_context(|| format!("parse the pyproject.toml beside {manifest_path}"))?;
            if let Some(module_name) = maturin_module_name_of(&pyproject)
                && module_name.rsplit('.').next() != Some(library_name.as_str())
            {
                scan.violations.push(format!(
                    "{manifest_path}: builds `{library_name}`, but its Python module is \
                     `{module_name}`; end the module name with the library's"
                ));
            }
        }
        manifests_by_library_name
            .entry(library_name)
            .or_default()
            .push(manifest_path);
    }
    for (library_name, manifest_paths) in manifests_by_library_name {
        if manifest_paths.len() > 1 {
            scan.violations.push(format!(
                "`{library_name}` is the native library of {}; in one cargo target directory each \
                 overwrites the other's, so name each for its package, as `_moq_native` is",
                manifest_paths.join(" and ")
            ));
        }
    }
    Ok(scan)
}

/// The name of the cdylib a manifest builds, or `None` if it builds none.
fn cdylib_name_of(manifest: &toml::Value) -> Option<String> {
    let library = manifest.get("lib")?;
    library
        .get("crate-type")?
        .as_array()?
        .iter()
        .any(|crate_type| crate_type.as_str() == Some("cdylib"))
        .then_some(())?;
    match library.get("name") {
        Some(name) => name.as_str().map(str::to_owned),
        None => Some(
            manifest
                .get("package")?
                .get("name")?
                .as_str()?
                .replace('-', "_"),
        ),
    }
}

/// `[tool.maturin] module-name`, if a pyproject states one.
fn maturin_module_name_of(pyproject: &toml::Value) -> Option<&str> {
    pyproject
        .get("tool")?
        .get("maturin")?
        .get("module-name")?
        .as_str()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a_package(folder: &str, library_name: &str, module_name: &str) -> CrateManifest {
        CrateManifest {
            manifest_path: format!("packages/{folder}/Cargo.toml"),
            cargo_toml: format!(
                "[package]\nname = \"{folder}\"\n[lib]\nname = \"{library_name}\"\n\
                 crate-type = [\"cdylib\", \"rlib\"]\n"
            ),
            pyproject_toml: Some(format!("[tool.maturin]\nmodule-name = \"{module_name}\"\n")),
        }
    }

    #[test]
    fn packages_of_one_native_library_name_are_refused() {
        let scan = scan(&[
            a_package("scene", "_native", "tatolab.scene._native"),
            a_package("moq", "_native", "tatolab.moq._native"),
            a_package("h264", "_h264_native", "tatolab.h264._h264_native"),
        ])
        .unwrap();
        assert_eq!(scan.cdylib_manifests_scanned, 3);
        assert_eq!(scan.violations.len(), 1, "{:?}", scan.violations);
        assert!(
            scan.violations[0].contains("packages/scene/Cargo.toml and packages/moq/Cargo.toml"),
            "{:?}",
            scan.violations
        );
    }

    #[test]
    fn a_module_imported_by_another_name_than_its_library_s_is_refused() {
        let scan = scan(&[a_package("scene", "_scene_native", "tatolab.scene._native")]).unwrap();
        assert_eq!(scan.violations.len(), 1, "{:?}", scan.violations);
        assert!(scan.violations[0].contains("`tatolab.scene._native`"));
    }

    #[test]
    fn a_crate_that_builds_no_cdylib_is_not_named() {
        let rlib = "[package]\nname = \"a\"\n[lib]\nname = \"same\"\ncrate-type = [\"rlib\"]\n";
        let scan = scan(
            &["a/Cargo.toml", "b/Cargo.toml"].map(|manifest_path| CrateManifest {
                manifest_path: manifest_path.to_owned(),
                cargo_toml: rlib.to_owned(),
                pyproject_toml: None,
            }),
        )
        .unwrap();
        assert_eq!(scan.cdylib_manifests_scanned, 0);
        assert!(scan.violations.is_empty());
    }

    #[test]
    fn a_cdylib_of_no_stated_name_takes_its_package_s() {
        let manifest: toml::Value =
            toml::from_str("[package]\nname = \"a-package\"\n[lib]\ncrate-type = [\"cdylib\"]\n")
                .unwrap();
        assert_eq!(cdylib_name_of(&manifest).as_deref(), Some("a_package"));
    }
}
