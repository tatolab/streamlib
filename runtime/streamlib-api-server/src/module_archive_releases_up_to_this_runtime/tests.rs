// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use std::collections::BTreeMap;
use std::sync::Mutex;

use streamlib::sdk::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;
use streamlib_runtime_client_contract::process_umask_kept_from_iceoryx2_listener_binds::create_directory_and_its_missing_parents_at_the_process_umask;
use uuid::Uuid;

const INDEX_PAGE: &str = r#"<!DOCTYPE html><html><body>
<a href="https://get.tatolab.com/files/tatolab_camera-0.72.11-cp312-abi3-manylinux_2_28_x86_64.whl#sha256=ab">tatolab_camera-0.72.11-cp312-abi3-manylinux_2_28_x86_64.whl</a>
<a href="https://get.tatolab.com/files/tatolab_camera-0.72.13-cp312-abi3-macosx_26_0_arm64.whl#sha256=cd">tatolab_camera-0.72.13-cp312-abi3-macosx_26_0_arm64.whl</a>
<a href="https://get.tatolab.com/files/tatolab_camera-0.72.13-cp312-abi3-manylinux_2_28_x86_64.whl#sha256=ef">tatolab_camera-0.72.13-cp312-abi3-manylinux_2_28_x86_64.whl</a>
<a href="https://get.tatolab.com/files/tatolab_camera-0.73.0-cp312-abi3-manylinux_2_28_x86_64.whl#sha256=01">tatolab_camera-0.73.0-cp312-abi3-manylinux_2_28_x86_64.whl</a>
<a href="https://get.tatolab.com/files/tatolab_camera-0.72.13rc1-cp312-abi3-manylinux_2_28_x86_64.whl#sha256=45">tatolab_camera-0.72.13rc1-cp312-abi3-manylinux_2_28_x86_64.whl</a>
<a href="https://get.tatolab.com/files/tatolab_camera-0.72.12.tar.gz#sha256=23">tatolab_camera-0.72.12.tar.gz</a>
</body></html>"#;

#[test]
fn the_releases_of_a_modules_wheels_are_read_off_its_index_page() {
    assert_eq!(
        the_wheel_releases_a_page_names(INDEX_PAGE, "tatolab-camera"),
        ["0.72.11", "0.72.13", "0.73.0", "0.72.13rc1"]
    );
    assert!(the_wheel_releases_a_page_names(INDEX_PAGE, "tatolab-rive").is_empty());
}

#[test]
fn the_newest_release_up_to_the_runtime_with_an_archive_is_imported() {
    let urls_tried = Mutex::new(Vec::new());
    let newest = the_newest_module_archive_among(
        "tatolab-camera",
        "0.72.14",
        &|_| {
            Ok(the_wheel_releases_a_page_names(
                INDEX_PAGE,
                "tatolab-camera",
            ))
        },
        &|url| {
            urls_tried.lock().unwrap().push(url.to_owned());
            if url.ends_with("-0.72.13.zip") {
                Err("the server answered 404 Not Found".to_owned())
            } else {
                Ok(PathBuf::from("/kept/archive.zip"))
            }
        },
    );

    assert_eq!(
        newest,
        Ok(Some(
            "https://get.tatolab.com/modules/tatolab-camera-0.72.11.zip".to_owned()
        ))
    );
    assert_eq!(
        *urls_tried.lock().unwrap(),
        [
            "https://get.tatolab.com/modules/tatolab-camera-0.72.13.zip",
            "https://get.tatolab.com/modules/tatolab-camera-0.72.11.zip",
        ],
        "a release after the runtime's, or a pre-release, is never tried"
    );
}

#[test]
fn a_module_with_no_release_up_to_the_runtime_or_no_archive_is_left_as_it_is() {
    let no_archive = |_: &str| Err::<PathBuf, _>("the server answered 404 Not Found".to_owned());
    assert_eq!(
        the_newest_module_archive_among(
            "tatolab-camera",
            "0.72.0",
            &|_| Ok(the_wheel_releases_a_page_names(
                INDEX_PAGE,
                "tatolab-camera"
            )),
            &|_| Ok(PathBuf::from("/kept/archive.zip")),
        ),
        Ok(None)
    );
    assert_eq!(
        the_newest_module_archive_among(
            "tatolab-camera",
            "0.72.14",
            &|_| Ok(the_wheel_releases_a_page_names(
                INDEX_PAGE,
                "tatolab-camera"
            )),
            &no_archive,
        ),
        Ok(None)
    );
    assert_eq!(
        the_newest_module_archive_among(
            "tatolab-camera",
            "0.72.14",
            &|_| Err("https://get.tatolab.com/simple/tatolab-camera/ answered 503".to_owned()),
            &no_archive,
        ),
        Err("https://get.tatolab.com/simple/tatolab-camera/ answered 503".to_owned())
    );
}

const CAMERA_0_72_14: &str = "https://get.tatolab.com/modules/tatolab-camera-0.72.14.zip";
const RIVE_0_72_14: &str = "https://get.tatolab.com/modules/tatolab-rive-0.72.14.zip";

#[test]
fn the_catalog_leaves_out_each_module_it_does_not_list_unless_it_was_not_read() {
    let catalogued = the_modules_a_catalog_lists(
        r#"{"catalog_version": 1, "entries": [{"name": "tatolab-camera"}, {"name": "tatolab-rive"}, {"title": "no name"}]}"#,
    );
    assert_eq!(
        catalogued,
        Ok(vec!["tatolab-camera".to_owned(), "tatolab-rive".to_owned()])
    );
    assert!(!is_left_out_by_the_catalog(&catalogued, "tatolab-camera"));
    assert!(is_left_out_by_the_catalog(
        &catalogued,
        "tatolab-compositor"
    ));
    let not_read = the_modules_a_catalog_lists("<html>");
    assert!(not_read.is_err());
    assert!(!is_left_out_by_the_catalog(&not_read, "tatolab-compositor"));
}

fn an_import_from(source: &str) -> ProjectImport {
    ProjectImport {
        project: Uuid::new_v4(),
        folder: "imported".to_owned(),
        source: source.to_owned(),
        version: "0".repeat(64),
        copied_files: BTreeMap::new(),
    }
}

fn the_newest_archive_published(distribution: &str) -> Result<Option<String>, String> {
    Ok(match distribution {
        "tatolab-camera" => Some(CAMERA_0_72_14.to_owned()),
        "tatolab-rive" => Some(RIVE_0_72_14.to_owned()),
        "tatolab-lights" => None,
        _ => return Err("https://get.tatolab.com/simple/ answered 503".to_owned()),
    })
}

#[test]
fn each_module_requirement_is_imported_and_each_module_archive_import_moved_to_the_newest() {
    let root = a_temporary_directory_at_owner_only_mode().unwrap();
    std::fs::write(
        root.path().join(PYPROJECT_FILE_NAME),
        "[project]\nname = \"lower-third\"\ndependencies = [\"tatolab-stream>=0.72\", \
         \"tatolab-rive>=0.70\", \"tatolab-lights\", \"tatolab-gone\", \"numpy\"]\n",
    )
    .unwrap();
    let camera = an_import_from("https://get.tatolab.com/modules/tatolab-camera-0.72.11.zip");
    let imports_as_copied = [
        camera.clone(),
        an_import_from(CAMERA_0_72_14),
        an_import_from("/home/jo/robot-arm"),
        an_import_from("https://example.com/modules/tatolab-camera-0.72.11.zip"),
    ];

    assert_eq!(
        the_module_archives_the_project_takes_at_this_runtime(
            root.path(),
            &imports_as_copied,
            &the_newest_archive_published,
        ),
        vec![
            ModuleArchiveImport::Moved {
                project: camera.project,
                source: CAMERA_0_72_14.to_owned(),
            },
            ModuleArchiveImport::Added {
                source: RIVE_0_72_14.to_owned(),
            },
        ],
        "an import already at the newest archive, one from elsewhere, the SDK, and a module \
         with no archive or no readable index are left as they are"
    );
}

#[test]
fn a_created_project_whose_modules_each_have_a_source_is_committed_with_them_as_requirements() {
    let root = a_temporary_directory_at_owner_only_mode().unwrap();
    let project_directory = root.path().join("lower-third");
    create_directory_and_its_missing_parents_at_the_process_umask(&project_directory).unwrap();
    std::fs::write(
        project_directory.join("tatolab-project.json"),
        streamlib_project_repository::TatolabProjectFile::of_a_new_project("lower-third")
            .canonical_bytes()
            .unwrap(),
    )
    .unwrap();
    let pyproject = "[project]\nname = \"lower-third\"\ndependencies = [\"tatolab-stream\", \
                     \"tatolab-camera\"]\n\n[tool.uv.sources]\ntatolab-camera = { path = \
                     \"/checkout/packages/tatolab-camera\", editable = false }\n";
    std::fs::write(project_directory.join(PYPROJECT_FILE_NAME), pyproject).unwrap();

    commit_a_created_project_with_its_modules_as_imports(&project_directory).unwrap();

    let project_repository = ProjectRepository::open(&project_directory).unwrap();
    assert!(project_repository.project_file().dependencies.is_empty());
    assert_eq!(
        std::fs::read_to_string(project_directory.join(PYPROJECT_FILE_NAME)).unwrap(),
        pyproject,
        "a module with a source of its own, as under a test root, is never fetched"
    );
    assert_eq!(
        project_repository
            .history()
            .commits_newest_first()
            .unwrap()
            .len(),
        1
    );
}
