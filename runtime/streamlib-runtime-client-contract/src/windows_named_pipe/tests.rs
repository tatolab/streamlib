// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::io::{Read, Write};

use super::*;
use crate::windows_user::access_list_test_support::{
    accounts_with_access_to_the_open_object, this_users_accounts,
};
use crate::windows_user::this_users_security_identifier;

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
fn a_write_of_no_bytes_reaches_the_reader_as_a_read_of_none() {
    let path = a_pipe_only_this_test_names("empty-write");
    let served =
        create_a_named_pipe_only_this_user_opens(&path, NamedPipeInstance::TheFirst).unwrap();
    let mut client = open_the_pipe(&path);
    assert_eq!(client.write(b"ask").unwrap(), 3);
    assert_eq!(client.write(b"").unwrap(), 0);
    assert_eq!(client.write(b"more").unwrap(), 4);

    let mut served = File::from(served);
    let mut read = [0u8; 16];
    assert_eq!(served.read(&mut read).unwrap(), 3);
    assert_eq!(served.read(&mut read).unwrap(), 0);
    assert_eq!(served.read(&mut read).unwrap(), 4);
}
