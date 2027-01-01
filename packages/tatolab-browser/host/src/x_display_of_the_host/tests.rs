// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn a_display_no_server_listens_on_takes_no_connection() {
    assert!(!the_x_display_takes_a_connection(Some(c":4093")));
}

#[test]
#[ignore = "needs an X server; run by hand with DISPLAY set"]
fn the_display_of_this_session_takes_a_connection() {
    assert!(the_x_display_takes_a_connection(None));
}
