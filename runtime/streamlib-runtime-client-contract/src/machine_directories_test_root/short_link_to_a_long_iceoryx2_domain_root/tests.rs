// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::machine_directories_test_root::test_machine_root_from;
use crate::owner_only_directory::OWNER_ONLY_DIRECTORY_MODE;
use std::ffi::OsString;

#[test]
fn a_short_root_keeps_its_iceoryx2_domain_inside_its_runtime_directory() {
    let root = test_machine_root_from(Some(OsString::from("/tmp/tl-abcd"))).unwrap();
    assert_eq!(
        root.iceoryx2_domain_root(501),
        Iceoryx2DomainRootOfATestMachineRoot::InsideTheRuntimeDirectory(PathBuf::from(
            "/tmp/tl-abcd/run/iox2"
        ))
    );
}

#[test]
fn a_long_root_keeps_its_iceoryx2_domain_behind_a_link_inside_the_budget_named_for_the_root() {
    let long_root = "/Users/someone-with-a-long-name/scratch/app176/proof-root";
    let root = test_machine_root_from(Some(OsString::from(long_root))).unwrap();
    let other_root =
        test_machine_root_from(Some(OsString::from(format!("{long_root}-two")))).unwrap();

    let Iceoryx2DomainRootOfATestMachineRoot::ShortLinkInTheSharedTemporaryDirectory {
        link,
        directory_it_names,
    } = root.iceoryx2_domain_root(u32::MAX)
    else {
        panic!("{long_root} is past the budget");
    };
    assert_eq!(
        directory_it_names,
        PathBuf::from(format!("{long_root}/run/iox2"))
    );
    assert!(link.starts_with("/tmp"), "{}", link.display());
    assert!(
        link.as_os_str().len() + engine_owned_iceoryx2_prefix_for_uid(u32::MAX).len()
            <= ICEORYX2_DOMAIN_ROOT_AND_PREFIX_BUDGET_BYTES,
        "{}",
        link.display()
    );
    assert_eq!(
        root.iceoryx2_domain_root(u32::MAX),
        Iceoryx2DomainRootOfATestMachineRoot::ShortLinkInTheSharedTemporaryDirectory {
            link: link.clone(),
            directory_it_names: directory_it_names.clone(),
        },
        "every process reading the root names the same link"
    );
    assert_ne!(
        other_root.iceoryx2_domain_root(u32::MAX),
        root.iceoryx2_domain_root(u32::MAX)
    );
    assert_ne!(
        root.iceoryx2_domain_root(1000),
        root.iceoryx2_domain_root(1001)
    );
}

#[test]
fn the_link_is_made_once_and_accepted_again_and_names_its_directory() {
    let scratch = crate::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let link = scratch.path().join("tl-iox2-link");
    let directory_it_names = scratch.path().join("root").join("run").join("iox2");
    let uid = crate::streamlib_runtime_directory::current_process_uid();

    link_the_short_iceoryx2_domain_root_to_its_directory(&link, &directory_it_names, uid).unwrap();
    link_the_short_iceoryx2_domain_root_to_its_directory(&link, &directory_it_names, uid)
        .expect("a second process accepts the link the first made");

    assert_eq!(std::fs::read_link(&link).unwrap(), directory_it_names);
    assert!(directory_it_names.is_dir());
    assert_eq!(
        std::fs::metadata(&directory_it_names).unwrap().mode() & 0o777,
        OWNER_ONLY_DIRECTORY_MODE
    );
}

#[test]
fn whatever_else_stands_at_the_link_is_refused_by_name() {
    let scratch = crate::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let directory_it_names = scratch.path().join("root").join("run").join("iox2");
    let uid = crate::streamlib_runtime_directory::current_process_uid();

    let link_elsewhere = scratch.path().join("link-elsewhere");
    std::os::unix::fs::symlink(scratch.path().join("elsewhere"), &link_elsewhere).unwrap();
    let file_at_the_link = scratch.path().join("a-file");
    std::fs::write(&file_at_the_link, b"").unwrap();

    for (link, what_is_wrong) in [
        (&link_elsewhere, "a link naming"),
        (&file_at_the_link, "something other than a symlink"),
    ] {
        let refusal =
            link_the_short_iceoryx2_domain_root_to_its_directory(link, &directory_it_names, uid)
                .unwrap_err()
                .to_string();
        assert!(refusal.contains(&link.display().to_string()), "{refusal}");
        assert!(refusal.contains(what_is_wrong), "{refusal}");
    }

    let refusal = link_the_short_iceoryx2_domain_root_to_its_directory(
        &link_elsewhere,
        &directory_it_names,
        uid.wrapping_add(1),
    )
    .unwrap_err()
    .to_string();
    assert!(refusal.contains("owned by uid"), "{refusal}");
}
