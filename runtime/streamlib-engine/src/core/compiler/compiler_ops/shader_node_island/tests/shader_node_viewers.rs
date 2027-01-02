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
    let mut comp = the_chain_placed_and_running();
    a_viewer_began_reading_the_image_of(&mut comp.graph, &comp.blur);
    a_viewer_began_reading_the_image_of(&mut comp.graph, &comp.blur);
    let placed_anew = the_shader_node_islands_a_live_edit_places_anew(
        &comp.graph,
        &[],
        &[],
        &[],
        std::slice::from_ref(&comp.blur),
    )
    .unwrap();
    assert_eq!(
        placed_anew,
        ShaderNodeIslandsALiveEditPlacesAnew {
            hosts_handed_their_island_anew: vec![comp.tint_again.clone()],
            fused_nodes_placed_anew: vec![comp.tint.clone()],
            nodes_whose_place_changes: vec![comp.blur.clone()],
            links_wired_anew: sorted(&comp.links[0..3]),
        }
    );
    compile_the_placement(&mut comp.graph, &placed_anew, &[]);
    assert_eq!(
        the_host_of_the_shader_node_island_of(&comp.graph, &comp.tint),
        comp.blur
    );
    assert!(!was_placed_fused_into_the_island_of_another(
        &comp.graph,
        &comp.blur
    ));

    assert_eq!(
        a_viewer_stopped_reading_the_image_of(&mut comp.graph, &comp.blur),
        None
    );
    let first_close = a_viewer_stopped_reading_the_image_of(&mut comp.graph, &comp.blur)
        .expect("the last viewer closed");
    // A viewer that opens again soon after finds blur out of its group, needing no placement,
    // and the close before it is no close for good.
    a_viewer_began_reading_the_image_of(&mut comp.graph, &comp.blur);
    assert!(!was_placed_fused_into_the_island_of_another(
        &comp.graph,
        &comp.blur
    ));
    assert!(!is_fused_into_the_shader_node_island_of_another(
        &comp.graph,
        &comp.blur
    ));
    let last_close = a_viewer_stopped_reading_the_image_of(&mut comp.graph, &comp.blur)
        .expect("the last viewer closed again");
    assert!(!the_last_viewer_closed_for_good(
        &mut comp.graph,
        &comp.blur,
        first_close
    ));
    assert!(!is_fused_into_the_shader_node_island_of_another(
        &comp.graph,
        &comp.blur
    ));
    assert!(the_last_viewer_closed_for_good(
        &mut comp.graph,
        &comp.blur,
        last_close
    ));
    let placed_anew = the_shader_node_islands_a_live_edit_places_anew(
        &comp.graph,
        &[],
        &[],
        &[],
        std::slice::from_ref(&comp.blur),
    )
    .unwrap();
    assert_eq!(
        placed_anew.hosts_handed_their_island_anew,
        vec![comp.tint_again.clone()]
    );
    assert_eq!(
        placed_anew.nodes_whose_place_changes,
        vec![comp.blur.clone()]
    );
    compile_the_placement(&mut comp.graph, &placed_anew, &[]);
    for member in [&comp.tint, &comp.blur] {
        assert!(was_placed_fused_into_the_island_of_another(
            &comp.graph,
            member
        ));
        assert_eq!(
            the_host_of_the_shader_node_island_of(&comp.graph, member),
            comp.tint_again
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
    let mut comp = the_chain_placed_and_running();
    a_viewer_began_reading_the_image_of(&mut comp.graph, &comp.blur);
    let first_close = a_viewer_stopped_reading_the_image_of(&mut comp.graph, &comp.blur)
        .expect("the last viewer closed");
    a_viewer_began_reading_the_image_of(&mut comp.graph, &comp.blur);
    let second_close = a_viewer_stopped_reading_the_image_of(&mut comp.graph, &comp.blur)
        .expect("the last viewer closed again");
    assert!(the_last_viewer_closed_for_good(
        &mut comp.graph,
        &comp.blur,
        second_close
    ));
    a_viewer_began_reading_the_image_of(&mut comp.graph, &comp.blur);
    let newest_close = a_viewer_stopped_reading_the_image_of(&mut comp.graph, &comp.blur)
        .expect("a viewer opened and closed after the count ended");
    assert!(!the_last_viewer_closed_for_good(
        &mut comp.graph,
        &comp.blur,
        first_close
    ));
    assert!(the_last_viewer_closed_for_good(
        &mut comp.graph,
        &comp.blur,
        newest_close
    ));
}

/// Working out the kernels a viewer's islands run leaves the graph telling where each node is
/// evaluated now, so a value set while they compile reaches the island that runs.
///
/// Mental-revert: counting the viewer before the kernels are compiled has the running group's
/// host handed its values without `blur`'s, which it still evaluates.
#[test]
fn working_out_the_kernels_of_a_viewer_leaves_the_group_as_it_runs() {
    let mut comp = the_chain_placed_and_running();
    let host = the_host_of_the_shader_node_island_of(&comp.graph, &comp.blur);
    the_kernels_of_the_islands_once_a_viewer_reads(&mut comp.graph, &comp.blur);
    assert_eq!(host, comp.tint_again);
    assert_eq!(
        the_host_of_the_shader_node_island_of(&comp.graph, &comp.blur),
        host
    );
}
