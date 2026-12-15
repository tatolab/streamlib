// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

/// A name's declarations count their epochs up under one id, each name
/// has an id of its own, and a table shared by the node outlives any one
/// helper, so a second helper's declaration counts on from the first's.
#[test]
fn a_program_s_epochs_count_up_under_one_id_for_as_long_as_its_node_lasts() {
    let epochs_of_the_node = std::sync::Arc::new(FrameProgramEpochsOfOneNode::of_the_node(
        Some(3),
        "scene_render".to_string(),
    ));
    let first = epochs_of_the_node
        .number_a_new_declaration_of("scene")
        .expect("a first declaration is numbered");
    let other = epochs_of_the_node
        .number_a_new_declaration_of("overlay")
        .expect("another program is numbered");
    let what_a_respawned_helper_reaches = std::sync::Arc::clone(&epochs_of_the_node);
    let again = what_a_respawned_helper_reaches
        .number_a_new_declaration_of("scene")
        .expect("a second declaration is numbered");
    assert_eq!(first.epoch, 1);
    assert_eq!(again.program_id, first.program_id);
    assert_eq!(again.epoch, 2);
    assert_ne!(other.program_id, first.program_id);
    assert_eq!(epochs_of_the_node.latest_of("scene"), Some(again));
    assert_eq!(
        epochs_of_the_node.identity_of("scene"),
        "frame program `scene` of node `scene_render` of project 3"
    );
}
