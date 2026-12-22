// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The dependencies of a small list, each checked by hand.

use super::super::{
    AccessUsage, DeclaredResource, DeclaredResourceKind, DeclaredTextureDescriptor,
    DependencyHazard, ExportedTexture, HistoryView, LoadOp, PassDeclaration, PassKind, PassList,
    PassStages, ResourceAccess, SubresourceRange,
};
use super::{
    color_target_cleared, depth_attachment, depth_target_cleared, drawn_and_sampled, edge,
    edge_over_history, full_screen_raster_pass, kernel_sampling_in_its_fragment_shader,
    sampled_by_the_fragment_shader,
};
use crate::core::rhi::TextureFormat;

/// A pass `name` sampling `reads`, bindings numbered in order, and clearing
/// `writes` as its color targets.
fn reading_and_drawing(
    name: &str,
    reads: &[ResourceAccess],
    writes: &[ResourceAccess],
) -> PassDeclaration {
    let read_count = u32::try_from(reads.len()).expect("a handful of reads");
    full_screen_raster_pass(
        name,
        kernel_sampling_in_its_fragment_shader(name, 0..read_count),
        reads.iter().chain(writes).cloned().collect(),
    )
}

/// Eight passes over a camera frame, an intermediate read twice then drawn
/// over twice, the picture handed on, a history read from the frame before
/// and written for the next, and a mip chain drawn, filled and sampled whole.
#[test]
fn a_small_lists_dependencies_are_the_ones_checked_by_hand() {
    use DependencyHazard::{ReadAfterWrite, WriteAfterRead, WriteAfterWrite};
    let mut list = PassList::default();
    let source = list.declare_resource(
        "camera frame",
        DeclaredResource::Imported(DeclaredResourceKind::Texture),
    );
    let intermediate = list.declare_resource(
        "intermediate",
        DeclaredResource::Transient(drawn_and_sampled(64, 64, TextureFormat::Rgba16Float)),
    );
    let picture = list.declare_resource(
        "picture",
        DeclaredResource::Exported(ExportedTexture {
            output_pool_key: "picture-pool".to_owned(),
            rotation_depth: 3,
            descriptor: drawn_and_sampled(64, 64, TextureFormat::Rgba8Unorm),
        }),
    );
    let history = list.declare_resource(
        "history",
        DeclaredResource::TemporalHistory(drawn_and_sampled(64, 64, TextureFormat::Rgba16Float)),
    );
    let chained = list.declare_resource(
        "chained",
        DeclaredResource::Transient(DeclaredTextureDescriptor {
            mip_level_count: 3,
            ..drawn_and_sampled(64, 64, TextureFormat::Rgba8Unorm)
        }),
    );
    let level = |mip_level| SubresourceRange::level_of_layer(mip_level, 0);
    let every_level = SubresourceRange {
        mip_levels: 0..3,
        array_layers: 0..1,
    };
    let passes = [
        // 0: the frame before's history is no write of this list.
        reading_and_drawing(
            "blur",
            &[
                sampled_by_the_fragment_shader(source, 0),
                sampled_by_the_fragment_shader(history, 1).of_history(HistoryView::Previous),
            ],
            &[color_target_cleared(intermediate, 0)],
        ),
        // 1
        reading_and_drawing(
            "grade",
            &[sampled_by_the_fragment_shader(intermediate, 0)],
            &[color_target_cleared(picture, 0)],
        ),
        // 2: this frame's history, a texture apart from the frame before's.
        reading_and_drawing(
            "keep",
            &[sampled_by_the_fragment_shader(intermediate, 0)],
            &[color_target_cleared(history, 0).of_history(HistoryView::Current)],
        ),
        // 3: drawn over after both of its reads.
        reading_and_drawing("overwrite", &[], &[color_target_cleared(intermediate, 0)]),
        // 4: drawn over again with nothing reading it between.
        reading_and_drawing(
            "overwrite again",
            &[],
            &[color_target_cleared(intermediate, 0)],
        ),
        // 5
        reading_and_drawing(
            "draw level 0",
            &[],
            &[color_target_cleared(chained, 0).of_subresources(level(0))],
        ),
        // 6
        PassDeclaration {
            name: "fill the chain".to_owned(),
            kind: PassKind::MipChainFill,
            accesses: vec![
                ResourceAccess::of(chained, AccessUsage::TransferSource, PassStages::TRANSFER)
                    .of_subresources(level(0)),
                ResourceAccess::of(
                    chained,
                    AccessUsage::TransferDestination,
                    PassStages::TRANSFER,
                )
                .of_subresources(SubresourceRange {
                    mip_levels: 1..3,
                    array_layers: 0..1,
                }),
            ],
        },
        // 7: level 0 from the pass that drew it, levels 1 and 2 from the fill.
        reading_and_drawing(
            "sample the chain",
            &[sampled_by_the_fragment_shader(chained, 0).of_subresources(every_level)],
            &[color_target_cleared(intermediate, 0)],
        ),
    ];
    for pass in passes {
        let name = pass.name.clone();
        list.push(pass)
            .unwrap_or_else(|refusal| panic!("pass {name:?} is refused: {refusal}"));
    }

    assert_eq!(
        list.dependency_edges(),
        vec![
            edge(0, 1, intermediate, ReadAfterWrite),
            edge(0, 2, intermediate, ReadAfterWrite),
            edge(1, 3, intermediate, WriteAfterRead),
            edge(2, 3, intermediate, WriteAfterRead),
            edge(3, 4, intermediate, WriteAfterWrite),
            edge(5, 6, chained, ReadAfterWrite),
            edge(5, 7, chained, ReadAfterWrite),
            edge(6, 7, chained, ReadAfterWrite),
            edge(4, 7, intermediate, WriteAfterWrite),
        ]
    );
}

/// This frame's history drawn, read beside the frame before's, then drawn
/// again: each edge names the view it is over, and the frame before's view,
/// which no pass of the list writes, is waited on by nothing.
#[test]
fn an_edge_over_temporal_history_names_the_view_it_is_over() {
    use DependencyHazard::{ReadAfterWrite, WriteAfterRead};
    let mut list = PassList::default();
    let history = list.declare_resource(
        "history",
        DeclaredResource::TemporalHistory(drawn_and_sampled(64, 64, TextureFormat::Rgba16Float)),
    );
    let blended = list.declare_resource(
        "blended",
        DeclaredResource::Transient(drawn_and_sampled(64, 64, TextureFormat::Rgba16Float)),
    );
    let passes = [
        reading_and_drawing(
            "draw this frame's history",
            &[],
            &[color_target_cleared(history, 0).of_history(HistoryView::Current)],
        ),
        reading_and_drawing(
            "blend both frames",
            &[
                sampled_by_the_fragment_shader(history, 0).of_history(HistoryView::Current),
                sampled_by_the_fragment_shader(history, 1).of_history(HistoryView::Previous),
            ],
            &[color_target_cleared(blended, 0)],
        ),
        reading_and_drawing(
            "draw this frame's history again",
            &[],
            &[color_target_cleared(history, 0).of_history(HistoryView::Current)],
        ),
    ];
    for pass in passes {
        let name = pass.name.clone();
        list.push(pass)
            .unwrap_or_else(|refusal| panic!("pass {name:?} is refused: {refusal}"));
    }

    assert_eq!(
        list.dependency_edges(),
        vec![
            edge_over_history(0, 1, history, HistoryView::Current, ReadAfterWrite),
            edge_over_history(1, 2, history, HistoryView::Current, WriteAfterRead),
        ]
    );
}

/// Fail-without-fix: count a depth target only tested as written, and each
/// test waits on the one before it.
#[test]
fn a_depth_only_tested_depends_on_what_wrote_it_and_on_no_other_reader() {
    use DependencyHazard::{ReadAfterWrite, WriteAfterRead};
    let mut list = PassList::default();
    let depth = list.declare_resource(
        "depth",
        DeclaredResource::Transient(depth_attachment(64, 64)),
    );
    let tested = ResourceAccess::target(depth, AccessUsage::DepthTargetOnlyTested, LoadOp::Load);
    for (name, reads, writes) in [
        ("write", vec![], vec![depth_target_cleared(depth)]),
        ("test", vec![], vec![tested.clone()]),
        ("test again", vec![], vec![tested]),
        ("write again", vec![], vec![depth_target_cleared(depth)]),
    ] {
        list.push(reading_and_drawing(name, &reads, &writes))
            .expect("the pass is declared");
    }
    assert_eq!(
        list.dependency_edges(),
        [
            edge(0, 1, depth, ReadAfterWrite),
            edge(0, 2, depth, ReadAfterWrite),
            edge(1, 3, depth, WriteAfterRead),
            edge(2, 3, depth, WriteAfterRead),
        ]
    );
}

#[test]
fn a_list_of_no_passes_has_no_dependencies() {
    assert!(PassList::default().dependency_edges().is_empty());
}
