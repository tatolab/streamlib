// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn an_unset_or_empty_root_is_refused_naming_the_variable() {
    for value in [None, Some(OsString::new())] {
        let refusal = test_machine_root_from(value).unwrap_err();
        assert_eq!(refusal, TestMachineRootRefusal::NotSet);
        assert!(
            refusal
                .to_string()
                .contains(TEST_MACHINE_ROOT_ENVIRONMENT_VARIABLE)
        );
    }
}

#[test]
fn a_relative_root_is_refused_by_name() {
    let refusal = test_machine_root_from(Some(OsString::from("tl-relative"))).unwrap_err();
    assert!(refusal.to_string().contains("\"tl-relative\""), "{refusal}");
    assert!(
        refusal.to_string().contains("not an absolute path"),
        "{refusal}"
    );
}

#[test]
fn every_machine_directory_sits_under_the_root() {
    let absolute_root = std::env::temp_dir().join("tl-abcd");
    let root = test_machine_root_from(Some(absolute_root.clone().into_os_string())).unwrap();
    assert_eq!(root.runtime_directory(), absolute_root.join("run"));
    assert_eq!(root.state_directory(), absolute_root.join("state"));
    assert_eq!(
        root.machine_runtime_lock_abstract_socket_name("tatolab-runtime"),
        format!("tatolab-runtime:{}", absolute_root.display())
    );
}

#[test]
fn a_named_port_is_read_and_an_unset_or_unparsable_one_is_refused_naming_the_variable() {
    assert_eq!(
        test_loopback_http_port_from(Some(OsString::from("14446"))),
        Ok(14446)
    );
    for value in [None, Some(OsString::new())] {
        let refusal = test_loopback_http_port_from(value).unwrap_err();
        assert_eq!(refusal, TestMachineRootRefusal::LoopbackHttpPortIsNotSet);
        assert!(
            refusal.to_string().starts_with(&format!(
                "{TEST_LOOPBACK_HTTP_PORT_ENVIRONMENT_VARIABLE} is not set"
            )),
            "{refusal}"
        );
    }
    for value in ["0", "65536", "http", "-1"] {
        let refusal = test_loopback_http_port_from(Some(OsString::from(value))).unwrap_err();
        assert_eq!(
            refusal.to_string(),
            format!(
                "{TEST_LOOPBACK_HTTP_PORT_ENVIRONMENT_VARIABLE} is \"{value}\", which is not a \
                 port from 1 to 65535"
            )
        );
    }
}
