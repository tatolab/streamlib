// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The textures the engine holds for a node's pass lists: allocated on first
//! use, allocated again when a name's shape changes, a temporal history
//! flipped once a frame writing it is submitted, and never shared by two
//! names.

use super::super::{
    HeldForAPassList, HeldForThePassListsAs, OneOffAcquisitionShape,
    OneOffAcquisitionsHeldForOneNode, ReplacedByOneTick,
    TEXTURES_HELD_FOR_THE_PASS_LISTS_OF_ONE_NODE_OF_ONE_SHAPE,
};
use crate::core::Result;
use crate::core::rhi::{TextureFormat, TextureUsages};

fn a_texture_of_width(width: u32) -> OneOffAcquisitionShape {
    OneOffAcquisitionShape::TextureHeldForThePassLists {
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

/// The textures `held` holds for `name`, as a tick that is then submitted
/// holds them: what the tick replaced is let go of with whatever the call
/// let go of.
fn held_by_an_accepted_tick(
    held: &mut OneOffAcquisitionsHeldForOneNode<usize>,
    name: &str,
    held_as: HeldForThePassListsAs,
    shape: &OneOffAcquisitionShape,
    allocate: impl FnMut() -> Result<(String, usize)>,
) -> (Result<HeldForAPassList>, Vec<(String, usize)>) {
    let mut replaced = ReplacedByOneTick::default();
    let (held_for_the_list, mut let_go_of) =
        held.held_for_its_pass_lists(name, held_as, shape, &mut replaced, allocate);
    let_go_of.extend(held.let_go_of_what_a_tick_replaced(replaced));
    (held_for_the_list, let_go_of)
}

/// The values of each acquisition `let_go_of` names, in order.
fn the_values_of(let_go_of: &[(String, usize)]) -> Vec<usize> {
    let mut values: Vec<usize> = let_go_of.iter().map(|(_, held)| *held).collect();
    values.sort_unstable();
    values
}

/// A shape change allocates again, and keeps what the name held, still
/// counted, for the tick to settle: submitted, what it held is let go of.
///
/// Red with what the name held let go of as it is replaced: the narrow
/// history is no longer counted before the tick settles.
#[test]
fn a_shape_change_allocates_again_and_lets_go_of_what_it_held_once_submitted() {
    let mut held: OneOffAcquisitionsHeldForOneNode<usize> =
        OneOffAcquisitionsHeldForOneNode::default();
    let mut allocations = NumberedAllocations::default();
    let narrow = a_texture_of_width(64);
    let wide = a_texture_of_width(128);
    held_by_an_accepted_tick(
        &mut held,
        "history",
        HeldForThePassListsAs::TemporalHistory,
        &narrow,
        || allocations.next(),
    )
    .0
    .expect("the narrow history");

    let mut replaced = ReplacedByOneTick::default();
    let (widened, let_go_of) = held.held_for_its_pass_lists(
        "history",
        HeldForThePassListsAs::TemporalHistory,
        &wide,
        &mut replaced,
        || allocations.next(),
    );
    widened.expect("the wide history");
    assert_eq!(allocations.made, 4, "two textures for each shape");
    assert!(
        let_go_of.is_empty(),
        "the narrow history is kept until the tick settles"
    );
    assert_eq!(held.held_or_reserved_count_of_shape(&narrow), 2);

    let let_go_of = held.let_go_of_what_a_tick_replaced(replaced);
    assert_eq!(
        the_values_of(&let_go_of),
        vec![1, 2],
        "both narrow textures are owed their release"
    );
    assert_eq!(held.held_or_reserved_count_of_shape(&narrow), 0);
    assert_eq!(held.held_or_reserved_count_of_shape(&wide), 2);
}

/// A tick refused or dropped after a shape change puts back what the name
/// held, written views included, and lets go of what it allocated in its
/// place.
///
/// Red with nothing put back: the name holds the wide history, never
/// written, and the narrow one is lost.
#[test]
fn a_shape_change_refused_puts_back_what_the_name_held() {
    let mut held: OneOffAcquisitionsHeldForOneNode<usize> =
        OneOffAcquisitionsHeldForOneNode::default();
    let mut allocations = NumberedAllocations::default();
    let narrow = a_texture_of_width(64);
    let wide = a_texture_of_width(128);
    let narrowed = held_by_an_accepted_tick(
        &mut held,
        "history",
        HeldForThePassListsAs::TemporalHistory,
        &narrow,
        || allocations.next(),
    )
    .0
    .expect("the narrow history");
    held.note_the_current_view_of_the_temporal_history_written("history");
    held.flip_the_temporal_history("history");
    let mut replaced = ReplacedByOneTick::default();
    held.held_for_its_pass_lists(
        "history",
        HeldForThePassListsAs::TemporalHistory,
        &wide,
        &mut replaced,
        || allocations.next(),
    )
    .0
    .expect("the wide history");

    let let_go_of = held.put_back_what_a_tick_replaced(replaced);
    assert_eq!(
        the_values_of(&let_go_of),
        vec![3, 4],
        "both wide textures are owed their release"
    );
    let put_back = held
        .already_held_for_its_pass_lists("history", HeldForThePassListsAs::TemporalHistory, &narrow)
        .expect("the narrow history is held again");
    assert_eq!(put_back.generation, narrowed.generation);
    assert!(put_back.previous_view_written, "its written view is kept");
    assert_eq!(held.held_or_reserved_count_of_shape(&narrow), 2);
    assert_eq!(held.held_or_reserved_count_of_shape(&wide), 0);
}

/// Two ticks in flight at once, each resizing a name of its own, each
/// settle only what they replaced: the one refused puts back its own name
/// and lets go of its own replacement, leaving the other tick's name, its
/// replacement and what it replaced held, for that tick to let go of once
/// submitted.
///
/// Red with a refused tick putting back what every tick in flight replaced:
/// the other tick's name holds its old history again, and the replacement
/// that tick is drawing into is let go of.
#[test]
fn each_tick_in_flight_settles_only_what_it_replaced() {
    let mut held: OneOffAcquisitionsHeldForOneNode<usize> =
        OneOffAcquisitionsHeldForOneNode::default();
    let mut allocations = NumberedAllocations::default();
    let narrow = a_texture_of_width(64);
    let wide = a_texture_of_width(128);
    for name in ["retained trail", "one-shot scratch"] {
        held_by_an_accepted_tick(
            &mut held,
            name,
            HeldForThePassListsAs::Transient,
            &narrow,
            || allocations.next(),
        )
        .0
        .expect("the narrow transient");
    }
    let mut replaced_by_the_retained_tick = ReplacedByOneTick::default();
    let retained_replacement = held
        .held_for_its_pass_lists(
            "retained trail",
            HeldForThePassListsAs::Transient,
            &wide,
            &mut replaced_by_the_retained_tick,
            || allocations.next(),
        )
        .0
        .expect("the retained tick's wide transient");
    let mut replaced_by_the_one_shot = ReplacedByOneTick::default();
    held.held_for_its_pass_lists(
        "one-shot scratch",
        HeldForThePassListsAs::Transient,
        &wide,
        &mut replaced_by_the_one_shot,
        || allocations.next(),
    )
    .0
    .expect("the one-shot's wide transient");

    let let_go_of = held.put_back_what_a_tick_replaced(replaced_by_the_one_shot);
    assert_eq!(
        the_values_of(&let_go_of),
        vec![4],
        "the one-shot's replacement alone"
    );
    assert!(
        held.already_held_for_its_pass_lists(
            "one-shot scratch",
            HeldForThePassListsAs::Transient,
            &narrow
        )
        .is_some(),
        "the one-shot's name holds its narrow transient again"
    );
    assert_eq!(
        held.already_held_for_its_pass_lists(
            "retained trail",
            HeldForThePassListsAs::Transient,
            &wide
        )
        .map(|held| held.current_handle_id),
        Some(retained_replacement.current_handle_id),
        "the retained tick's name still holds what it is drawing into"
    );

    let let_go_of = held.let_go_of_what_a_tick_replaced(replaced_by_the_retained_tick);
    assert_eq!(
        the_values_of(&let_go_of),
        vec![1],
        "the retained tick's narrow transient"
    );
    assert_eq!(held.held_or_reserved_count_of_shape(&narrow), 1);
    assert_eq!(held.held_or_reserved_count_of_shape(&wide), 1);
}

/// A tick replacing one name twice, refused, puts back what the last
/// accepted tick left the name, and lets go of both its replacements.
///
/// Red with what a tick replaced put back in the order it replaced it: the
/// name holds the tick's first replacement, which no accepted tick declared.
#[test]
fn a_name_replaced_twice_by_a_refused_tick_holds_what_it_held_before() {
    let mut held: OneOffAcquisitionsHeldForOneNode<usize> =
        OneOffAcquisitionsHeldForOneNode::default();
    let mut allocations = NumberedAllocations::default();
    let narrow = a_texture_of_width(64);
    held_by_an_accepted_tick(
        &mut held,
        "glow",
        HeldForThePassListsAs::Transient,
        &narrow,
        || allocations.next(),
    )
    .0
    .expect("the narrow transient");
    let mut replaced = ReplacedByOneTick::default();
    for width in [128, 256] {
        held.held_for_its_pass_lists(
            "glow",
            HeldForThePassListsAs::Transient,
            &a_texture_of_width(width),
            &mut replaced,
            || allocations.next(),
        )
        .0
        .expect("a wider transient");
    }

    let let_go_of = held.put_back_what_a_tick_replaced(replaced);
    assert_eq!(the_values_of(&let_go_of), vec![2, 3], "both replacements");
    assert!(
        held.already_held_for_its_pass_lists("glow", HeldForThePassListsAs::Transient, &narrow)
            .is_some(),
        "the name holds its narrow transient again"
    );
    assert_eq!(held.held_or_reserved_count_of_shape(&narrow), 1);
}

#[test]
fn a_transient_is_allocated_on_first_use_and_kept_while_its_shape_holds() {
    let mut held: OneOffAcquisitionsHeldForOneNode<usize> =
        OneOffAcquisitionsHeldForOneNode::default();
    let mut allocations = NumberedAllocations::default();
    let shape = a_texture_of_width(64);

    let first = held_by_an_accepted_tick(
        &mut held,
        "bloom",
        HeldForThePassListsAs::Transient,
        &shape,
        || allocations.next(),
    )
    .0
    .expect("the first frame allocates");
    let second = held_by_an_accepted_tick(
        &mut held,
        "bloom",
        HeldForThePassListsAs::Transient,
        &shape,
        || allocations.next(),
    )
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
fn a_temporal_history_reads_last_frames_texture_once_the_frame_is_flipped() {
    let mut held: OneOffAcquisitionsHeldForOneNode<usize> =
        OneOffAcquisitionsHeldForOneNode::default();
    let mut allocations = NumberedAllocations::default();
    let shape = a_texture_of_width(64);
    let mut frame = || {
        held_by_an_accepted_tick(
            &mut held,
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
    let second = held_by_an_accepted_tick(
        &mut held,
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
    let glow = held_by_an_accepted_tick(
        &mut held,
        "glow",
        HeldForThePassListsAs::Transient,
        &shape,
        || allocations.next(),
    )
    .0
    .expect("glow");
    let streaks = held_by_an_accepted_tick(
        &mut held,
        "streaks",
        HeldForThePassListsAs::Transient,
        &shape,
        || allocations.next(),
    )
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
    let (refused, let_go_of) = held_by_an_accepted_tick(
        &mut held,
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
    held_by_an_accepted_tick(
        &mut held,
        "history",
        HeldForThePassListsAs::TemporalHistory,
        &shape,
        || allocations.next(),
    )
    .0
    .expect("the history");

    assert_eq!(held.release_every_held_acquisition().len(), 2);
    held_by_an_accepted_tick(
        &mut held,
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
    held_by_an_accepted_tick(
        &mut held,
        "trail",
        HeldForThePassListsAs::TemporalHistory,
        &shape,
        || allocations.next(),
    )
    .0
    .expect("the history");
    for filler in 2..TEXTURES_HELD_FOR_THE_PASS_LISTS_OF_ONE_NODE_OF_ONE_SHAPE {
        held_by_an_accepted_tick(
            &mut held,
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
        TEXTURES_HELD_FOR_THE_PASS_LISTS_OF_ONE_NODE_OF_ONE_SHAPE,
        "the node holds as many of the shape as it may"
    );

    let (transient, let_go_of) = held_by_an_accepted_tick(
        &mut held,
        "trail",
        HeldForThePassListsAs::Transient,
        &shape,
        || allocations.next(),
    );

    let transient = transient.expect("the change of kind is not refused at the limit");
    assert!(transient.previous_handle_id.is_none());
    assert_eq!(
        let_go_of.len(),
        2,
        "both textures of the history are owed their release"
    );
    assert_eq!(
        held.held_or_reserved_count_of_shape(&shape),
        TEXTURES_HELD_FOR_THE_PASS_LISTS_OF_ONE_NODE_OF_ONE_SHAPE - 1
    );
}

/// Two programs of a node name one transient, one drawing it whole first and
/// one reading it: whichever ran first, both draw through the texture the node
/// holds of its own once the reading one asked for it, and neither allocates
/// again as they take turns.
///
/// Red with the kinds told apart both ways: each turn lets go of the other's
/// texture and allocates its own.
#[test]
fn two_programs_naming_one_transient_settle_on_the_nodes_own_texture() {
    let mut held: OneOffAcquisitionsHeldForOneNode<usize> =
        OneOffAcquisitionsHeldForOneNode::default();
    let mut allocations = NumberedAllocations::default();
    let shape = a_texture_of_width(64);
    let mut drawn_through = |held_as| {
        held_by_an_accepted_tick(&mut held, "shared by two", held_as, &shape, || {
            allocations.next()
        })
        .0
        .expect("a transient")
        .current_handle_id
    };
    let of_the_project = drawn_through(HeldForThePassListsAs::TransientOfTheProject);
    let its_own = drawn_through(HeldForThePassListsAs::Transient);
    assert_ne!(of_the_project, its_own);
    for held_as in [
        HeldForThePassListsAs::TransientOfTheProject,
        HeldForThePassListsAs::Transient,
        HeldForThePassListsAs::TransientOfTheProject,
    ] {
        assert_eq!(drawn_through(held_as), its_own);
    }
    assert_eq!(allocations.made, 2);
}

/// A transient keeps its generation while its shape holds, and a
/// reallocation, after its shape changes or as the other kind, holds it
/// under a new one.
///
/// Mental-revert: holding every allocation under one generation answers the
/// widened transient's generation as the narrow one's, though its texture is
/// another.
#[test]
fn a_transient_reallocated_bumps_its_generation() {
    let mut held: OneOffAcquisitionsHeldForOneNode<usize> =
        OneOffAcquisitionsHeldForOneNode::default();
    let mut allocations = NumberedAllocations::default();
    let narrow = a_texture_of_width(64);
    let wide = a_texture_of_width(128);
    let mut held_as = |held_as: HeldForThePassListsAs, shape: &OneOffAcquisitionShape| {
        held_by_an_accepted_tick(&mut held, "glow", held_as, shape, || allocations.next())
            .0
            .expect("the transient")
    };

    let first = held_as(HeldForThePassListsAs::Transient, &narrow);
    let kept = held_as(HeldForThePassListsAs::Transient, &narrow);
    let widened = held_as(HeldForThePassListsAs::Transient, &wide);
    let as_a_history = held_as(HeldForThePassListsAs::TemporalHistory, &wide);

    assert_eq!(
        kept.generation, first.generation,
        "a transient kept in its shape keeps its generation"
    );
    assert_ne!(widened.current_handle_id, first.current_handle_id);
    assert!(
        widened.generation > first.generation,
        "a transient reallocated in another shape is held under a new generation: {:?} after {:?}",
        widened.generation,
        first.generation
    );
    assert!(
        as_a_history.generation > widened.generation,
        "a name reallocated as the other kind is held under a new generation: {:?} after {:?}",
        as_a_history.generation,
        widened.generation
    );
}

/// A temporal history's previous texture reads as never written from its
/// allocation, through a flip after a list that did not write its current
/// texture, until a list writes its current texture and the history flips.
///
/// Mental-revert: noting the current texture written without flipping, or
/// flipping without carrying what was written, reads the previous texture as
/// written or unwritten in the wrong frame.
#[test]
fn a_history_s_previous_reads_as_never_written_until_a_list_writes_its_current_view_and_flips() {
    let mut held: OneOffAcquisitionsHeldForOneNode<usize> =
        OneOffAcquisitionsHeldForOneNode::default();
    let mut allocations = NumberedAllocations::default();
    let shape = a_texture_of_width(64);
    let mut frame = |held: &mut OneOffAcquisitionsHeldForOneNode<usize>| {
        held_by_an_accepted_tick(
            held,
            "trail",
            HeldForThePassListsAs::TemporalHistory,
            &shape,
            || allocations.next(),
        )
        .0
        .expect("the history")
    };

    assert!(
        !frame(&mut held).previous_view_written,
        "a history just allocated holds nothing written"
    );
    held.flip_the_temporal_history("trail");
    assert!(
        !frame(&mut held).previous_view_written,
        "a list that did not write the current texture leaves the previous one unwritten"
    );
    held.note_the_current_view_of_the_temporal_history_written("trail");
    assert!(
        !frame(&mut held).previous_view_written,
        "the texture written is still the current one until the history flips"
    );
    held.flip_the_temporal_history("trail");
    let after_the_flip = frame(&mut held);
    assert!(
        after_the_flip.previous_view_written,
        "the texture the list wrote is the previous one once the history flips"
    );
    held.flip_the_temporal_history("trail");
    assert!(
        !frame(&mut held).previous_view_written,
        "the other texture, which no list wrote, is the previous one after the next flip"
    );
    assert!(
        !frame(&mut held).previous_view_written
            && frame(&mut held).generation == after_the_flip.generation,
        "a flip keeps the history's generation"
    );
}

/// A tick at the shape's limit, resizing one name onto the shape another
/// name leaves, has the other name's kept texture give way rather than be
/// refused: the reservation fits once the kept texture of that shape is let
/// go of. Refused after, the tick puts back the names it still keeps and
/// lets go of the one that gave way, which then holds nothing.
///
/// Red with kept textures counted until the tick settles: the resize onto
/// the shape is refused at the limit, and so is every retry.
#[test]
fn a_kept_texture_gives_way_at_the_shape_s_limit() {
    let mut held: OneOffAcquisitionsHeldForOneNode<usize> =
        OneOffAcquisitionsHeldForOneNode::default();
    let mut allocations = NumberedAllocations::default();
    let narrow = a_texture_of_width(64);
    let middle = a_texture_of_width(128);
    let wide = a_texture_of_width(256);
    for name in std::iter::once("leaving".to_string()).chain(
        (1..TEXTURES_HELD_FOR_THE_PASS_LISTS_OF_ONE_NODE_OF_ONE_SHAPE)
            .map(|filler| format!("filler {filler}")),
    ) {
        held_by_an_accepted_tick(
            &mut held,
            &name,
            HeldForThePassListsAs::Transient,
            &middle,
            || allocations.next(),
        )
        .0
        .expect("a transient below the limit");
    }
    held_by_an_accepted_tick(
        &mut held,
        "arriving",
        HeldForThePassListsAs::Transient,
        &narrow,
        || allocations.next(),
    )
    .0
    .expect("the narrow transient");
    assert_eq!(
        held.held_or_reserved_count_of_shape(&middle),
        TEXTURES_HELD_FOR_THE_PASS_LISTS_OF_ONE_NODE_OF_ONE_SHAPE,
        "the node holds as many of the middle shape as it may"
    );

    let mut replaced = ReplacedByOneTick::default();
    let mut let_go_of = Vec::new();
    for (name, shape) in [("leaving", &wide), ("arriving", &middle)] {
        let (resized, released) = held.held_for_its_pass_lists(
            name,
            HeldForThePassListsAs::Transient,
            shape,
            &mut replaced,
            || allocations.next(),
        );
        resized.unwrap_or_else(|refusal| panic!("{name} resized onto its new shape: {refusal}"));
        let_go_of.extend(released);
    }
    assert_eq!(
        the_values_of(&let_go_of),
        vec![1],
        "the leaving name's kept middle texture gave way"
    );
    assert_eq!(
        held.held_or_reserved_count_of_shape(&middle),
        TEXTURES_HELD_FOR_THE_PASS_LISTS_OF_ONE_NODE_OF_ONE_SHAPE
    );

    let let_go_of = held.put_back_what_a_tick_replaced(replaced);
    assert_eq!(
        the_values_of(&let_go_of),
        vec![
            TEXTURES_HELD_FOR_THE_PASS_LISTS_OF_ONE_NODE_OF_ONE_SHAPE + 2,
            TEXTURES_HELD_FOR_THE_PASS_LISTS_OF_ONE_NODE_OF_ONE_SHAPE + 3
        ],
        "the tick's wide and middle textures"
    );
    assert!(
        held.already_held_for_its_pass_lists("arriving", HeldForThePassListsAs::Transient, &narrow)
            .is_some(),
        "the arriving name, still kept, is put back"
    );
    assert!(
        !held.holds_textures_for_its_pass_lists_under("leaving"),
        "the name whose kept texture gave way holds nothing"
    );
    assert_eq!(held.held_or_reserved_count_of_shape(&wide), 0);
    assert_eq!(
        held.held_or_reserved_count_of_shape(&middle),
        TEXTURES_HELD_FOR_THE_PASS_LISTS_OF_ONE_NODE_OF_ONE_SHAPE - 1
    );
}
