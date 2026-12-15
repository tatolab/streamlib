// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The textures the engine holds for a node's pass lists: allocated on first
//! use, allocated again when a name's shape changes, a temporal history
//! flipped once a frame writing it is submitted, and never shared by two
//! names.

use super::super::{
    HeldForThePassListsAs, ONE_OFF_ACQUISITIONS_ONE_NODE_MAY_HOLD_OF_ONE_SHAPE,
    OneOffAcquisitionShape, OneOffAcquisitionsHeldForOneNode,
};
use crate::core::Result;
use crate::core::rhi::{TextureFormat, TextureUsages};

fn a_texture_of_width(width: u32) -> OneOffAcquisitionShape {
    OneOffAcquisitionShape::Texture {
        width,
        height: 64,
        format: TextureFormat::Rgba16Float,
        usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
    }
}

/// Allocations numbered in the order they are made, each its own handle id.
#[derive(Default)]
struct NumberedAllocations {
    made: usize,
}

impl NumberedAllocations {
    fn next(&mut self) -> Result<(String, usize)> {
        self.made += 1;
        Ok((format!("held-{}", self.made), self.made))
    }
}

#[test]
fn a_transient_is_allocated_on_first_use_and_kept_while_its_shape_holds() {
    let mut held: OneOffAcquisitionsHeldForOneNode<usize> =
        OneOffAcquisitionsHeldForOneNode::default();
    let mut allocations = NumberedAllocations::default();
    let shape = a_texture_of_width(64);

    let first = held
        .held_for_its_pass_lists("bloom", HeldForThePassListsAs::Transient, &shape, || {
            allocations.next()
        })
        .0
        .expect("the first frame allocates");
    let second = held
        .held_for_its_pass_lists("bloom", HeldForThePassListsAs::Transient, &shape, || {
            allocations.next()
        })
        .0
        .expect("the next frame keeps it");

    assert_eq!(
        allocations.made, 1,
        "one allocation for every frame of one shape"
    );
    assert_eq!(first.current_handle_id, second.current_handle_id);
    assert!(
        first.previous_handle_id.is_none(),
        "a transient has no previous frame"
    );
    assert_eq!(
        held.held_or_reserved_count_of_shape(&shape),
        1,
        "counted against the node"
    );
}

#[test]
fn a_shape_change_allocates_again_and_lets_go_of_what_it_held() {
    let mut held: OneOffAcquisitionsHeldForOneNode<usize> =
        OneOffAcquisitionsHeldForOneNode::default();
    let mut allocations = NumberedAllocations::default();
    let narrow = a_texture_of_width(64);
    let wide = a_texture_of_width(128);
    let (narrowed, nothing_let_go_of) = held.held_for_its_pass_lists(
        "history",
        HeldForThePassListsAs::TemporalHistory,
        &narrow,
        || allocations.next(),
    );
    narrowed.expect("the narrow history");
    assert!(nothing_let_go_of.is_empty());

    let (widened, let_go_of) = held.held_for_its_pass_lists(
        "history",
        HeldForThePassListsAs::TemporalHistory,
        &wide,
        || allocations.next(),
    );
    widened.expect("the wide history");

    assert_eq!(allocations.made, 4, "two textures for each shape");
    let mut let_go_of: Vec<usize> = let_go_of.iter().map(|(_, held)| *held).collect();
    let_go_of.sort_unstable();
    assert_eq!(
        let_go_of,
        vec![1, 2],
        "both narrow textures are owed their release"
    );
    assert_eq!(held.held_or_reserved_count_of_shape(&narrow), 0);
    assert_eq!(held.held_or_reserved_count_of_shape(&wide), 2);
}

#[test]
fn a_temporal_history_reads_last_frames_texture_once_the_frame_is_flipped() {
    let mut held: OneOffAcquisitionsHeldForOneNode<usize> =
        OneOffAcquisitionsHeldForOneNode::default();
    let mut allocations = NumberedAllocations::default();
    let shape = a_texture_of_width(64);
    let mut frame = || {
        held.held_for_its_pass_lists(
            "anti-aliasing history",
            HeldForThePassListsAs::TemporalHistory,
            &shape,
            || allocations.next(),
        )
        .0
        .expect("the history")
    };
    let first = frame();
    let unflipped = frame();
    assert_eq!(
        (
            first.current_handle_id.clone(),
            first.previous_handle_id.clone()
        ),
        (unflipped.current_handle_id, unflipped.previous_handle_id),
        "nothing flips the history but a frame submitted"
    );
    drop(frame);

    held.flip_the_temporal_history("anti-aliasing history");
    let second = held
        .held_for_its_pass_lists(
            "anti-aliasing history",
            HeldForThePassListsAs::TemporalHistory,
            &shape,
            || allocations.next(),
        )
        .0
        .expect("the history");

    assert_ne!(
        first.current_handle_id,
        first.previous_handle_id.clone().expect("two textures")
    );
    assert_eq!(
        second.previous_handle_id.as_ref(),
        Some(&first.current_handle_id),
        "the second frame reads what the first wrote"
    );
    assert_eq!(
        second.current_handle_id,
        first.previous_handle_id.expect("two textures")
    );
    assert_eq!(allocations.made, 2);
}

#[test]
fn two_names_of_one_shape_never_share_a_texture() {
    let mut held: OneOffAcquisitionsHeldForOneNode<usize> =
        OneOffAcquisitionsHeldForOneNode::default();
    let mut allocations = NumberedAllocations::default();
    let shape = a_texture_of_width(64);
    let glow = held
        .held_for_its_pass_lists("glow", HeldForThePassListsAs::Transient, &shape, || {
            allocations.next()
        })
        .0
        .expect("glow");
    let streaks = held
        .held_for_its_pass_lists("streaks", HeldForThePassListsAs::Transient, &shape, || {
            allocations.next()
        })
        .0
        .expect("streaks");

    assert_ne!(glow.current_handle_id, streaks.current_handle_id);
    assert_eq!(held.held_or_reserved_count_of_shape(&shape), 2);
}

#[test]
fn a_refused_allocation_holds_nothing_new_and_lets_go_of_the_half_made_history() {
    let mut held: OneOffAcquisitionsHeldForOneNode<usize> =
        OneOffAcquisitionsHeldForOneNode::default();
    let shape = a_texture_of_width(64);
    let mut made = 0;
    let (refused, let_go_of) = held.held_for_its_pass_lists(
        "history",
        HeldForThePassListsAs::TemporalHistory,
        &shape,
        || {
            made += 1;
            if made == 2 {
                Err(crate::core::Error::GpuError(
                    "out of device memory".to_string(),
                ))
            } else {
                Ok((format!("held-{made}"), made))
            }
        },
    );
    let refusal = refused.expect_err("the second texture is refused");

    assert!(
        refusal.to_string().contains("out of device memory"),
        "{refusal}"
    );
    assert_eq!(
        let_go_of,
        vec![("held-1".to_string(), 1)],
        "the first texture is owed its release"
    );
    assert_eq!(held.held_count(), 0, "nothing new is held");
    assert_eq!(held.held_or_reserved_count_of_shape(&shape), 0);
}

#[test]
fn the_helpers_teardown_lets_go_of_what_its_pass_lists_held() {
    let mut held: OneOffAcquisitionsHeldForOneNode<usize> =
        OneOffAcquisitionsHeldForOneNode::default();
    let mut allocations = NumberedAllocations::default();
    let shape = a_texture_of_width(64);
    held.held_for_its_pass_lists(
        "history",
        HeldForThePassListsAs::TemporalHistory,
        &shape,
        || allocations.next(),
    )
    .0
    .expect("the history");

    assert_eq!(held.release_every_held_acquisition().len(), 2);
    held.held_for_its_pass_lists(
        "history",
        HeldForThePassListsAs::TemporalHistory,
        &shape,
        || allocations.next(),
    )
    .0
    .expect("a list after the teardown allocates afresh");
    assert_eq!(allocations.made, 4);
}

/// A name declared as the other kind in the shape it holds lets go of its
/// textures before it reserves new ones, so a node holding as many of the
/// shape as it may is not refused for the change.
///
/// Mental-revert: reserving before letting go of the history counts its two
/// textures against the shape, and the transient is refused at the limit.
#[test]
fn a_change_of_kind_alone_lets_go_before_it_reserves() {
    let mut held: OneOffAcquisitionsHeldForOneNode<usize> =
        OneOffAcquisitionsHeldForOneNode::default();
    let mut allocations = NumberedAllocations::default();
    let shape = a_texture_of_width(64);
    held.held_for_its_pass_lists(
        "trail",
        HeldForThePassListsAs::TemporalHistory,
        &shape,
        || allocations.next(),
    )
    .0
    .expect("the history");
    for filler in 2..ONE_OFF_ACQUISITIONS_ONE_NODE_MAY_HOLD_OF_ONE_SHAPE {
        held.held_for_its_pass_lists(
            &format!("filler {filler}"),
            HeldForThePassListsAs::Transient,
            &shape,
            || allocations.next(),
        )
        .0
        .expect("a transient below the limit");
    }
    assert_eq!(
        held.held_or_reserved_count_of_shape(&shape),
        ONE_OFF_ACQUISITIONS_ONE_NODE_MAY_HOLD_OF_ONE_SHAPE,
        "the node holds as many of the shape as it may"
    );

    let (transient, let_go_of) =
        held.held_for_its_pass_lists("trail", HeldForThePassListsAs::Transient, &shape, || {
            allocations.next()
        });

    let transient = transient.expect("the change of kind is not refused at the limit");
    assert!(transient.previous_handle_id.is_none());
    assert_eq!(
        let_go_of.len(),
        2,
        "both textures of the history are owed their release"
    );
    assert_eq!(
        held.held_or_reserved_count_of_shape(&shape),
        ONE_OFF_ACQUISITIONS_ONE_NODE_MAY_HOLD_OF_ONE_SHAPE - 1
    );
}
