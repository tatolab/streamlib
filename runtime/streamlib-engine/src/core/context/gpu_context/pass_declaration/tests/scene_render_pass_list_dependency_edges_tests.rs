// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Scene Render's frame's dependencies, derived from its declarations alone.

use super::super::{DependencyHazard, HistoryView};
use super::scene_render_pass_list_fixture::scene_render_pass_list;
use super::{edge, edge_over_history};

/// The passes, by index: 0 the cards' copy in, 1 shadows, 2 depth and
/// normals, 3 and 4 occlusion, 5 and 6 reflections, 7 color, 8
/// anti-aliasing, 9 to 12 bloom down, 13 to 15 bloom up, 16 and 17 light
/// wrap, 18 the tone map, 19 the scene-linear tone map and 20 the depth
/// copied out.
///
/// The reflections and the anti-aliasing read the previous frame's history,
/// which no pass of this frame writes, so they wait on nothing for it; every
/// pass after the anti-aliasing reads the history it writes this frame. The
/// color pass clears the depth attachment the depth and normals pass drew,
/// and nothing reads it between, so it waits on that write alone.
#[test]
fn scene_render_pass_list_dependency_edges() {
    use DependencyHazard::{ReadAfterWrite, WriteAfterWrite};
    let (list, resources) = scene_render_pass_list();
    assert_eq!(list.passes().len(), 21);
    let [down_0, down_1, down_2, down_3] = resources.bloom_down;
    let [up_0, up_1, up_2] = resources.bloom_up;
    let [wrap_0, wrap_1] = resources.light_wrap;
    let read_after_write = |from, to, resource| edge(from, to, resource, ReadAfterWrite);
    let read_after_write_of_this_frames_history = |from, to, resource| {
        edge_over_history(from, to, resource, HistoryView::Current, ReadAfterWrite)
    };

    assert_eq!(
        list.dependency_edges(),
        vec![
            read_after_write(0, 1, resources.card_landing),
            read_after_write(0, 2, resources.card_landing),
            read_after_write(2, 3, resources.nearness),
            read_after_write(2, 3, resources.normals),
            read_after_write(3, 4, resources.occlusion_scanned),
            read_after_write(2, 5, resources.nearness),
            read_after_write(2, 5, resources.normals),
            read_after_write(2, 6, resources.nearness),
            read_after_write(2, 6, resources.normals),
            read_after_write(5, 6, resources.reflections_traced),
            read_after_write(0, 7, resources.card_landing),
            read_after_write(1, 7, resources.shadow_atlas),
            read_after_write(4, 7, resources.occlusion),
            read_after_write(6, 7, resources.reflections),
            read_after_write(2, 7, resources.nearness),
            edge(2, 7, resources.depth_attachment, WriteAfterWrite),
            read_after_write(7, 8, resources.hdr_color),
            read_after_write(2, 8, resources.nearness),
            read_after_write(7, 8, resources.shown_as_it_arrives),
            read_after_write(7, 8, resources.video_light),
            read_after_write_of_this_frames_history(8, 9, resources.history),
            read_after_write(9, 10, down_0),
            read_after_write(10, 11, down_1),
            read_after_write(11, 12, down_2),
            read_after_write(12, 13, down_3),
            read_after_write(11, 13, down_2),
            read_after_write(13, 14, up_2),
            read_after_write(10, 14, down_1),
            read_after_write(14, 15, up_1),
            read_after_write(9, 15, down_0),
            read_after_write_of_this_frames_history(8, 16, resources.history),
            read_after_write_of_this_frames_history(8, 16, resources.video_history),
            read_after_write(16, 17, wrap_0),
            read_after_write_of_this_frames_history(8, 18, resources.history),
            read_after_write_of_this_frames_history(8, 18, resources.video_history),
            read_after_write(15, 18, up_0),
            read_after_write(17, 18, wrap_1),
            read_after_write_of_this_frames_history(8, 19, resources.history),
            read_after_write_of_this_frames_history(8, 19, resources.video_history),
            read_after_write(15, 19, up_0),
            read_after_write(17, 19, wrap_1),
            read_after_write(2, 20, resources.nearness),
        ]
    );
}

/// Nothing in Scene Render's frame waits on the pictures it hands on, the
/// geometry it pulls or the dome's backdrop: no pass of it writes them.
#[test]
fn scene_render_waits_on_nothing_it_only_reads_or_only_hands_on() {
    let (list, resources) = scene_render_pass_list();
    let edges = list.dependency_edges();
    for untouched in [
        resources.vertices,
        resources.indices,
        resources.backdrop,
        resources.card_frame,
        resources.shadow_depth,
        resources.render,
        resources.scene_linear,
        resources.depth,
    ] {
        assert!(
            edges.iter().all(|edge| edge.resource != untouched),
            "no pass waits over {untouched}: {edges:?}"
        );
    }
}
