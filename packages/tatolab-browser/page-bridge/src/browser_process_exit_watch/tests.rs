// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn the_browser_process_pid_is_read_from_its_switch_and_nothing_else() {
    let arguments = |listed: &[&str]| {
        listed
            .iter()
            .map(|argument| argument.to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        browser_process_pid_named_in(arguments(&[
            "tatolab-browser-subprocess",
            "--type=renderer",
            "--tatolab-browser-process-pid=4242",
        ])),
        Some(4242)
    );
    assert_eq!(
        browser_process_pid_named_in(arguments(&[
            "tatolab-browser-subprocess",
            "--type=gpu-process"
        ])),
        None
    );
    assert_eq!(
        browser_process_pid_named_in(arguments(&["--tatolab-browser-process-pid=not-a-pid"])),
        None
    );
}
