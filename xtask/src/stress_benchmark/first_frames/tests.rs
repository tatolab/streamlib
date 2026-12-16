// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

const BOUND: Duration = Duration::from_secs(900);

const RUNNING: ProjectListing = ProjectListing {
    line: None,
    state: ProjectState::Running,
};

fn pass<'a>(
    drawing: usize,
    node_not_ready: Option<&'a NodeNotReady>,
    waited: Duration,
) -> FirstFramesPass<'a> {
    FirstFramesPass {
        drawing,
        scene_render_count: 1,
        project: &RUNNING,
        node_not_ready,
        waited,
        bound: BOUND,
    }
}

#[test]
fn the_wait_ends_once_every_scene_render_draws_and_waits_while_a_node_starts() {
    let starting = NodeNotReady::StillStarting("scene_render is Pending and Healthy".to_owned());
    assert_eq!(
        after_the_pass(&pass(1, None, Duration::from_secs(5))),
        FirstFramesWait::Drawn
    );
    assert_eq!(
        after_the_pass(&pass(0, Some(&starting), Duration::from_secs(5))),
        FirstFramesWait::KeepWaiting
    );
}

/// Mental-revert: a wait that gives up only on a failed project waits out its whole bound on a
/// node whose helper cannot import its module.
#[test]
fn a_node_that_cannot_start_ends_the_wait_at_once_naming_it() {
    let raising = NodeNotReady::Unhealthy(
        "scene_render: its helper raised: AttributeError: DrawingTextures".to_owned(),
    );
    let FirstFramesWait::GiveUp(why) =
        after_the_pass(&pass(0, Some(&raising), Duration::from_secs(5)))
    else {
        panic!("an unhealthy node ends the wait");
    };
    assert!(why.contains("scene_render: its helper raised"), "{why}");
}

#[test]
fn a_failed_project_ends_the_wait_naming_its_listing() {
    let failed = ProjectListing {
        line: Some("P1 Stress failed its venv did not sync".to_owned()),
        state: ProjectState::Failed,
    };
    let FirstFramesWait::GiveUp(why) = after_the_pass(&FirstFramesPass {
        project: &failed,
        ..pass(0, None, Duration::from_secs(5))
    }) else {
        panic!("a failed project ends the wait");
    };
    assert!(why.contains("its venv did not sync"), "{why}");
}

/// While its project is prepared, the runtime holds each node as written and reports it
/// unhealthy, its node code not read yet; that ends nothing.
///
/// Mental-revert: giving up on any unhealthy node gives up on every project while its venv
/// syncs.
#[test]
fn a_node_held_while_its_project_is_prepared_is_waited_on() {
    let held = NodeNotReady::Unhealthy(
        "scene: its type `tatolab.scene:Scene` was not described, so the node is held as \
         written and runs nothing: its project is being prepared"
            .to_owned(),
    );
    let preparing = FirstFramesPass {
        project: &ProjectListing {
            line: None,
            state: ProjectState::Other,
        },
        ..pass(0, Some(&held), Duration::from_secs(5))
    };
    assert_eq!(after_the_pass(&preparing), FirstFramesWait::KeepWaiting);
}

/// Mental-revert: an unbounded wait keeps waiting on a node that never draws and never reports
/// itself unhealthy.
#[test]
fn a_scene_render_that_never_draws_ends_the_wait_at_its_bound_naming_the_node_not_ready() {
    let starting = NodeNotReady::StillStarting("scene_render is Restarting and Healthy".to_owned());
    assert_eq!(
        after_the_pass(&pass(0, Some(&starting), BOUND - Duration::from_secs(1))),
        FirstFramesWait::KeepWaiting
    );
    let FirstFramesWait::GiveUp(why) = after_the_pass(&pass(0, Some(&starting), BOUND)) else {
        panic!("the wait ends at its bound");
    };
    assert!(why.contains("0 of 1 Scene Render(s) drew within"), "{why}");
    assert!(why.contains("scene_render is Restarting"), "{why}");
}

/// Mental-revert: a give-up that drops the log's end names the node but not the error it
/// raised.
#[test]
fn a_give_up_quotes_the_end_of_the_log_after_why() {
    let end_of_the_log = [
        "[error] Traceback (most recent call last):".to_owned(),
        "[error] AttributeError: module 'tatolab.scene._native' has no attribute \
         'DrawingTextures'"
            .to_owned(),
    ];
    assert_eq!(
        with_the_end_of_the_log("scene_render cannot start", &end_of_the_log),
        "scene_render cannot start; the end of the log:\n  \
         [error] Traceback (most recent call last):\n  \
         [error] AttributeError: module 'tatolab.scene._native' has no attribute \
         'DrawingTextures'"
    );
    assert_eq!(
        with_the_end_of_the_log("scene_render cannot start", &[]),
        "scene_render cannot start; the project log holds no record of a node not drawing"
    );
}

#[test]
fn the_end_of_the_log_quoted_is_of_the_nodes_not_drawing() {
    let line = |node: &str, level: &str, message: &str| {
        format!(
            r#"{{"host_ts":1,"level":"{level}","message":"{message}","node_run_id":"{node}","attrs":{{}}}}"#
        )
    };
    let project_log = [
        line("Pdrawing", "debug", "Scene Render drew a frame"),
        line("Pbroken", "info", "helper process started"),
        r#"{"host_ts":2,"level":"info","message":"a record of the runtime's own","attrs":{}}"#
            .to_owned(),
        line("Pbroken", "error", "ImportError: no DrawingTextures"),
        line("Pdrawing", "debug", "Scene Render drew a frame"),
        "a line the runtime is still writing".to_owned(),
    ]
    .join("\n");
    let drawing = BTreeSet::from(["Pdrawing".to_owned()]);
    assert_eq!(
        end_of_the_log_of_the_nodes_not_drawing(&project_log, &drawing, 1),
        ["[error] ImportError: no DrawingTextures"]
    );
    assert_eq!(
        end_of_the_log_of_the_nodes_not_drawing(&project_log, &drawing, 5),
        [
            "[info] helper process started",
            "[error] ImportError: no DrawingTextures"
        ]
    );
    let everything_drawing = BTreeSet::from(["Pdrawing".to_owned(), "Pbroken".to_owned()]);
    assert_eq!(
        end_of_the_log_of_the_nodes_not_drawing(&project_log, &everything_drawing, 1),
        ["[debug] Scene Render drew a frame"],
        "with no node outside the drawing ones, the log's own end"
    );
}
