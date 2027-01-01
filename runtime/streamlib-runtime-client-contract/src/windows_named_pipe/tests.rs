// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::windows_user::access_list_test_support::{
    accounts_with_access_to_the_open_object, this_users_accounts,
};

fn a_pipe_only_this_test_names(name: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(format!(
        r"\\.\pipe\tatolab-test-{name}-{}",
        std::process::id()
    ))
}

fn open_the_pipe(path: &Path) -> File {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .expect("this user opens its own pipe")
}

#[test]
fn the_local_apis_pipe_names_this_user_system_and_administrators_alone() {
    let path = a_pipe_only_this_test_names("private");
    let served =
        create_a_named_pipe_only_this_user_opens(&path, NamedPipeInstance::TheFirst).unwrap();

    assert_eq!(
        accounts_with_access_to_the_open_object(&served),
        this_users_accounts()
    );
}

#[test]
fn a_second_first_instance_is_refused_and_one_more_is_not() {
    let path = a_pipe_only_this_test_names("instances");
    let _served =
        create_a_named_pipe_only_this_user_opens(&path, NamedPipeInstance::TheFirst).unwrap();

    assert_eq!(
        create_a_named_pipe_only_this_user_opens(&path, NamedPipeInstance::TheFirst)
            .unwrap_err()
            .kind(),
        io::ErrorKind::PermissionDenied
    );
    create_a_named_pipe_only_this_user_opens(&path, NamedPipeInstance::OneMore).unwrap();
}

#[test]
fn a_client_learns_which_process_and_user_serve_the_pipe() {
    let path = a_pipe_only_this_test_names("served-by");
    let _served =
        create_a_named_pipe_only_this_user_opens(&path, NamedPipeInstance::TheFirst).unwrap();
    let client = open_the_pipe(&path);

    assert_eq!(
        process_id_serving_the_named_pipe(&client).unwrap(),
        std::process::id()
    );
    let owner = owner_of_the_named_pipe(&client).unwrap();
    assert_eq!(
        owner.security_identifier,
        this_users_security_identifier().unwrap()
    );
    assert_eq!(owner.account_name, std::env::var("USERNAME").ok());
}

#[test]
fn a_pipe_this_user_owns_is_not_refused() {
    let path = a_pipe_only_this_test_names("own");
    let _served =
        create_a_named_pipe_only_this_user_opens(&path, NamedPipeInstance::TheFirst).unwrap();

    refuse_a_named_pipe_another_user_owns(&open_the_pipe(&path)).unwrap();
}

#[test]
fn a_pipe_another_user_owns_is_refused_naming_them() {
    let refusal_of = |account_name: Option<&str>| {
        refuse_an_owner_other_than(
            "S-1-5-21-1-2-3-1001",
            &NamedPipeOwner {
                security_identifier: "S-1-5-21-1-2-3-1002".to_owned(),
                account_name: account_name.map(str::to_owned),
            },
        )
        .unwrap_err()
    };

    assert_eq!(
        refusal_of(Some("someone")).kind(),
        io::ErrorKind::PermissionDenied
    );
    assert_eq!(
        refusal_of(Some("someone")).to_string(),
        "it is served by another user, someone"
    );
    assert_eq!(
        refusal_of(None).to_string(),
        "it is served by another user, S-1-5-21-1-2-3-1002"
    );
}

#[test]
fn an_open_while_the_one_instance_serves_another_client_is_told_apart() {
    let path = a_pipe_only_this_test_names("busy");
    let _served = create_the_only_instance_of_a_named_pipe_everyone_may_read(&path).unwrap();
    let _first_client = open_the_pipe(&path);

    let refused = std::fs::File::open(&path).unwrap_err();

    assert!(
        every_instance_of_the_named_pipe_is_busy(&refused),
        "{refused}"
    );
}
