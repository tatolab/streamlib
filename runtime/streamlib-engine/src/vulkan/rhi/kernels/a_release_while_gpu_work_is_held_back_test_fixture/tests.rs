// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

/// A release that ended before the work was let go ended while it was
/// held, however late the watching thread saw it end; one that ended after
/// ended once it was let go; one never seen ending did neither.
#[test]
fn a_release_is_placed_by_when_it_ended_against_when_the_work_was_let_go() {
    let released_since = Instant::now();
    let release_ended_at = released_since + Duration::from_millis(400);
    let the_work_was_let_go_at = released_since + Duration::from_millis(500);

    assert_eq!(
        what_a_release_seen_ending_did(
            None,
            Some((released_since, release_ended_at)),
            the_work_was_let_go_at
        ),
        (Some(Duration::from_millis(400)), false),
        "a release that ended before the work was let go, seen only after the watch, was \
         taken as waiting for that work"
    );
    assert_eq!(
        what_a_release_seen_ending_did(
            None,
            Some((
                released_since,
                the_work_was_let_go_at + Duration::from_millis(1)
            )),
            the_work_was_let_go_at
        ),
        (None, true)
    );
    assert_eq!(
        what_a_release_seen_ending_did(None, None, the_work_was_let_go_at),
        (None, false)
    );
}
