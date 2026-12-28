// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::windows_user::access_list_test_support::{
    accounts_with_access_to_the_open_object, this_users_accounts,
};

fn a_name_no_other_run_has(object: &str) -> String {
    format!(r"Local\Tatolab.Test.{object}.{}", std::process::id())
}

#[test]
fn an_object_is_found_there_while_a_holder_has_it_and_made_anew_after() {
    let name = a_name_no_other_run_has("held-and-let-go");
    let first = create_an_event_only_this_user_opens(&name).unwrap();
    assert!(!first.was_there_already);
    let second = create_an_event_only_this_user_opens(&name).unwrap();
    assert!(second.was_there_already);
    drop((first, second));
    assert!(
        !create_an_event_only_this_user_opens(&name)
            .unwrap()
            .was_there_already
    );
}

#[test]
fn shared_memory_and_events_name_this_user_system_and_administrators_alone() {
    let memory =
        create_shared_memory_only_this_user_opens(&a_name_no_other_run_has("memory"), 4096)
            .unwrap();
    let event = create_an_event_only_this_user_opens(&a_name_no_other_run_has("event")).unwrap();
    for object in [memory, event] {
        assert_eq!(
            accounts_with_access_to_the_open_object(&object.handle),
            this_users_accounts()
        );
    }
}

#[test]
fn shared_memory_already_there_is_taken_from_this_user_and_from_no_other_account() {
    const ANOTHER_ACCOUNT: &str = "S-1-5-21-1-2-3-1001";
    let name = a_name_no_other_run_has("owned");
    let _first = create_shared_memory_only_this_user_opens(&name, 4096).unwrap();

    let found = create_shared_memory_only_this_user_opens(&name, 4096).unwrap();

    assert!(found.was_there_already);
    let refusal = refuse_an_object_not_owned_by(ANOTHER_ACCOUNT, &found.handle).unwrap_err();
    assert_eq!(refusal.kind(), io::ErrorKind::PermissionDenied);
    let this_user = this_users_security_identifier().unwrap();
    assert!(refusal.to_string().contains(this_user), "{refusal}");
}
