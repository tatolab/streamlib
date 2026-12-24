// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

fn names_and_states(
    work: &BackgroundWorkOfOneNode,
) -> Vec<(&str, NodeBackgroundWorkStateOnTheWire)> {
    work.pieces()
        .iter()
        .map(|piece| (piece.name.as_str(), piece.state))
        .collect()
}

#[test]
fn a_piece_keeps_its_place_until_it_begins_again() {
    use NodeBackgroundWorkStateOnTheWire::{Done, Failed, UnderWay};
    let mut work = BackgroundWorkOfOneNode::default();
    work.report_under_way("fetch", None).unwrap();
    work.report_under_way("bake", Some(0.25)).unwrap();
    work.report_under_way("fetch", Some(0.5)).unwrap();
    assert_eq!(
        serde_json::to_value(work.pieces()).unwrap(),
        serde_json::json!([
            {"name": "fetch", "state": "under_way", "share_done": 0.5},
            {"name": "bake", "state": "under_way", "share_done": 0.25},
        ])
    );

    work.report_failed("fetch", "the server is gone").unwrap();
    work.report_done("bake").unwrap();
    assert_eq!(
        serde_json::to_value(work.pieces()).unwrap(),
        serde_json::json!([
            {"name": "fetch", "state": "failed", "failed_because": "the server is gone"},
            {"name": "bake", "state": "done"},
        ])
    );

    work.report_under_way("fetch", None).unwrap();
    assert_eq!(
        names_and_states(&work),
        [("bake", Done), ("fetch", UnderWay)]
    );
    work.report_failed("never begun", "no room").unwrap();
    work.forget_the_work_under_way();
    assert_eq!(
        names_and_states(&work),
        [("bake", Done), ("never begun", Failed)]
    );
}

#[test]
fn a_report_out_of_shape_is_refused_and_changes_nothing() {
    let mut work = BackgroundWorkOfOneNode::default();
    work.report_under_way("fetch", Some(1.0)).unwrap();
    let before = work.clone();
    for share in [-0.01, 1.01, f64::NAN, f64::INFINITY] {
        assert!(matches!(
            work.report_under_way("fetch", Some(share)),
            Err(BackgroundWorkReportRefused::ShareOutOfRange(_))
        ));
    }
    assert_eq!(
        work.report_done(""),
        Err(BackgroundWorkReportRefused::NameEmptyOrTooLong(0))
    );
    assert_eq!(
        work.report_done(&"n".repeat(BYTES_A_BACKGROUND_WORK_NAME_HOLDS + 1)),
        Err(BackgroundWorkReportRefused::NameEmptyOrTooLong(
            BYTES_A_BACKGROUND_WORK_NAME_HOLDS + 1
        ))
    );
    assert_eq!(
        work.report_failed("fetch", ""),
        Err(BackgroundWorkReportRefused::ReasonEmpty)
    );
    assert_eq!(work, before);
}

#[test]
fn a_full_list_lets_go_of_the_oldest_piece_that_ended_and_never_of_one_under_way() {
    let mut work = BackgroundWorkOfOneNode::default();
    for piece in 0..PIECES_OF_BACKGROUND_WORK_ONE_NODE_SHOWS {
        work.report_under_way(&format!("piece {piece}"), None)
            .unwrap();
    }
    assert_eq!(
        work.report_under_way("one more", None),
        Err(BackgroundWorkReportRefused::TooManyUnderWay(
            "one more".to_owned()
        ))
    );
    work.report_done("piece 5").unwrap();
    work.report_done("piece 9").unwrap();
    work.report_under_way("one more", None).unwrap();
    let names: Vec<_> = work.pieces().iter().map(|piece| &piece.name).collect();
    assert_eq!(names.len(), PIECES_OF_BACKGROUND_WORK_ONE_NODE_SHOWS);
    assert!(!names.iter().any(|name| *name == "piece 5"));
    assert!(names.iter().any(|name| *name == "piece 9"));
}

#[test]
fn what_a_helper_tells_is_kept_as_told_and_refused_as_the_nodes_own_report_is() {
    let mut reported = BackgroundWorkOfOneNode::default();
    reported
        .report_failed("fetch", "the server is gone")
        .unwrap();
    reported.report_under_way("bake", Some(0.25)).unwrap();
    reported.report_done("read").unwrap();
    assert_eq!(
        BackgroundWorkOfOneNode::told_by_a_helper(reported.pieces().to_vec()),
        Ok(reported.clone())
    );

    let under_way = |name: String, share_done| NodeBackgroundWorkOnTheWire {
        name,
        state: NodeBackgroundWorkStateOnTheWire::UnderWay,
        share_done,
        failed_because: None,
    };
    let one_too_many = (0..=PIECES_OF_BACKGROUND_WORK_ONE_NODE_SHOWS)
        .map(|number| under_way(format!("piece {number}"), None))
        .collect();
    assert!(matches!(
        BackgroundWorkOfOneNode::told_by_a_helper(one_too_many),
        Err(BackgroundWorkReportRefused::TooManyUnderWay(_))
    ));
    assert!(matches!(
        BackgroundWorkOfOneNode::told_by_a_helper(vec![under_way("bake".to_owned(), Some(2.0))]),
        Err(BackgroundWorkReportRefused::ShareOutOfRange(_))
    ));
    assert_eq!(
        BackgroundWorkOfOneNode::told_by_a_helper(vec![NodeBackgroundWorkOnTheWire {
            state: NodeBackgroundWorkStateOnTheWire::Failed,
            ..under_way("bake".to_owned(), None)
        }]),
        Err(BackgroundWorkReportRefused::ReasonEmpty)
    );
}
