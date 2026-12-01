// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

/// A viewer reading a fused node's Image splits the running group as a second reader does: the
/// node evaluates an island of its own while the viewer stays open, writing its Image, and fuses
/// into its reader's group again once the viewer closes; the group's host keeps running.
///
/// Mental-revert: leaving a viewer out of the fusion rule keeps `blur` fused, writing nothing.
#[test]
fn a_viewer_of_a_fused_node_splits_the_running_group_until_it_closes() {
    let mut stream = the_chain_placed_and_running();
    assert!(a_viewer_began_reading_the_image_of(
        &mut stream.graph,
        &stream.blur
    ));
    assert!(!a_viewer_began_reading_the_image_of(
        &mut stream.graph,
        &stream.blur
    ));
    let placed_anew = the_shader_node_islands_a_live_edit_places_anew(
        &stream.graph,
        &[],
        &[],
        &[],
        std::slice::from_ref(&stream.blur),
    )
    .unwrap();
    assert_eq!(
        placed_anew,
        ShaderNodeIslandsALiveEditPlacesAnew {
            hosts_handed_their_island_anew: vec![stream.tint_again.clone()],
            fused_nodes_placed_anew: vec![stream.tint.clone()],
            nodes_whose_place_changes: vec![stream.blur.clone()],
            links_wired_anew: sorted(&stream.links[0..3]),
        }
    );
    compile_the_placement(&mut stream.graph, &placed_anew, &[]);
    assert_eq!(
        the_host_of_the_shader_node_island_of(&stream.graph, &stream.tint),
        stream.blur
    );
    assert!(!was_placed_fused_into_the_island_of_another(
        &stream.graph,
        &stream.blur
    ));

    assert_eq!(
        a_viewer_stopped_reading_the_image_of(&mut stream.graph, &stream.blur),
        None
    );
    let first_close = a_viewer_stopped_reading_the_image_of(&mut stream.graph, &stream.blur)
        .expect("the last viewer closed");
    // A viewer that opens again soon after finds blur out of its group, needing no placement,
    // and the close before it is no close for good.
    assert!(a_viewer_began_reading_the_image_of(
        &mut stream.graph,
        &stream.blur
    ));
    assert!(!was_placed_fused_into_the_island_of_another(
        &stream.graph,
        &stream.blur
    ));
    assert!(!is_fused_into_the_shader_node_island_of_another(
        &stream.graph,
        &stream.blur
    ));
    let last_close = a_viewer_stopped_reading_the_image_of(&mut stream.graph, &stream.blur)
        .expect("the last viewer closed again");
    assert!(!the_last_viewer_closed_for_good(
        &mut stream.graph,
        &stream.blur,
        first_close
    ));
    assert!(!is_fused_into_the_shader_node_island_of_another(
        &stream.graph,
        &stream.blur
    ));
    assert!(the_last_viewer_closed_for_good(
        &mut stream.graph,
        &stream.blur,
        last_close
    ));
    let placed_anew = the_shader_node_islands_a_live_edit_places_anew(
        &stream.graph,
        &[],
        &[],
        &[],
        std::slice::from_ref(&stream.blur),
    )
    .unwrap();
    assert_eq!(
        placed_anew.hosts_handed_their_island_anew,
        vec![stream.tint_again.clone()]
    );
    assert_eq!(
        placed_anew.nodes_whose_place_changes,
        vec![stream.blur.clone()]
    );
    compile_the_placement(&mut stream.graph, &placed_anew, &[]);
    for member in [&stream.tint, &stream.blur] {
        assert!(was_placed_fused_into_the_island_of_another(
            &stream.graph,
            member
        ));
        assert_eq!(
            the_host_of_the_shader_node_island_of(&stream.graph, member),
            stream.tint_again
        );
    }
}

/// A close made before a node's viewers were counted anew never confirms a close made after: the
/// later close's confirmation ran first and ended the count, then a viewer opened and closed again.
///
/// Mental-revert: naming each close by a count kept on the node names the new close as the first,
/// so the late confirmation of the first close takes the cooldown off the new one.
#[test]
fn a_close_before_the_viewers_were_counted_anew_confirms_none_after() {
    let mut stream = the_chain_placed_and_running();
    assert!(a_viewer_began_reading_the_image_of(
        &mut stream.graph,
        &stream.blur
    ));
    let first_close = a_viewer_stopped_reading_the_image_of(&mut stream.graph, &stream.blur)
        .expect("the last viewer closed");
    assert!(a_viewer_began_reading_the_image_of(
        &mut stream.graph,
        &stream.blur
    ));
    let second_close = a_viewer_stopped_reading_the_image_of(&mut stream.graph, &stream.blur)
        .expect("the last viewer closed again");
    assert!(the_last_viewer_closed_for_good(
        &mut stream.graph,
        &stream.blur,
        second_close
    ));
    assert!(a_viewer_began_reading_the_image_of(
        &mut stream.graph,
        &stream.blur
    ));
    let newest_close = a_viewer_stopped_reading_the_image_of(&mut stream.graph, &stream.blur)
        .expect("a viewer opened and closed after the count ended");
    assert!(!the_last_viewer_closed_for_good(
        &mut stream.graph,
        &stream.blur,
        first_close
    ));
    assert!(the_last_viewer_closed_for_good(
        &mut stream.graph,
        &stream.blur,
        newest_close
    ));
}
