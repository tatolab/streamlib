// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use streamlib_surface_client::GpuPoolClaimTableRowLeasedToASlot;

use super::*;

fn a_hand_over_of_one_row(
    row_index: u32,
    pool_slot_key: &str,
    row_lease_number: u64,
) -> GpuPoolClaimTableHandOver {
    GpuPoolClaimTableHandOver {
        claimant_column_index: 2,
        rows_leased_to_slots: vec![GpuPoolClaimTableRowLeasedToASlot {
            row_index,
            pool_slot_key: pool_slot_key.to_string(),
            row_lease_number,
        }],
    }
}

fn the_frame(pool: [u8; 16], slot: u32, generation: u64) -> GpuPoolSlotFrameDescriptorBody {
    GpuPoolSlotFrameDescriptorBody {
        pool,
        slot,
        generation,
        timeline_value: 0,
        image_layout: 0,
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn a_hand_over_handle_of(
    engine_side: &GpuPoolClaimTableSharedRows,
) -> SurfaceShareTransferredHandle {
    engine_side.handle_to_share().try_clone_to_owned().unwrap()
}

#[cfg(target_os = "macos")]
fn a_hand_over_handle_of(
    engine_side: &GpuPoolClaimTableSharedRows,
) -> SurfaceShareTransferredHandle {
    engine_side.memory_entry_send_right().unwrap()
}

fn a_table_and_its_engine_side() -> (
    GpuPoolClaimTablesOfThisImporter,
    GpuPoolClaimTableSharedRows,
    [u8; 16],
) {
    let engine_side = GpuPoolClaimTableSharedRows::create("importer-claims").unwrap();
    let pool = [7u8; 16];
    let row_lease_number = engine_side.rows()[3].begin_a_lease();
    let tables = GpuPoolClaimTablesOfThisImporter::default();
    tables
        .adopt_a_hand_over(
            pool,
            a_hand_over_handle_of(&engine_side),
            a_hand_over_of_one_row(3, "slot-d", row_lease_number),
        )
        .unwrap();
    (tables, engine_side, pool)
}

#[test]
fn a_row_the_engine_leased_again_since_the_hand_over_is_a_slot_this_importer_does_not_know() {
    let (tables, engine_side, pool) = a_table_and_its_engine_side();
    engine_side.rows()[3].publish_generation(5);
    assert!(tables.knows_the_slot_of(&the_frame(pool, 3, 5)));

    engine_side.rows()[3].begin_a_lease();
    engine_side.rows()[3].publish_generation(6);

    assert!(
        !tables.knows_the_slot_of(&the_frame(pool, 3, 6)),
        "the row's slot is asked for again rather than read as the slot before's"
    );
}

#[test]
fn a_read_frame_is_claimed_in_shared_memory_until_its_last_holder_drops() {
    let (tables, engine_side, pool) = a_table_and_its_engine_side();
    engine_side.rows()[3].publish_generation(5);
    assert_eq!(
        tables.note_a_pooled_frame(the_frame(pool, 3, 5)).as_deref(),
        Some("slot-d")
    );

    let GpuPoolFrameClaimAttemptOfThisImporter::Claimed(claim) =
        tables.claim_the_frame_named("slot-d#5")
    else {
        panic!("the frame read is claimed");
    };
    let GpuPoolFrameClaimAttemptOfThisImporter::Claimed(same_claim) =
        tables.claim_the_frame_named("slot-d#5")
    else {
        panic!("a second claim of a held frame reuses the first");
    };
    assert!(Arc::ptr_eq(&claim, &same_claim));
    assert!(engine_side.rows()[3].is_claimed());

    drop(claim);
    assert!(engine_side.rows()[3].is_claimed());
    drop(same_claim);
    assert!(!engine_side.rows()[3].is_claimed());
    assert!(tables.live_claim_of("slot-d#5").is_none());
}

#[test]
fn a_frame_the_slot_moved_past_is_refused_as_recycled() {
    let (tables, engine_side, pool) = a_table_and_its_engine_side();
    tables.note_a_pooled_frame(the_frame(pool, 3, 5));
    engine_side.rows()[3].publish_generation(6);

    assert!(matches!(
        tables.claim_the_frame_named("slot-d#5"),
        GpuPoolFrameClaimAttemptOfThisImporter::Recycled(GpuPoolFrameRecycled {
            claimed_generation: 5,
            published_generation: 6,
            ..
        })
    ));
    assert!(!engine_side.rows()[3].is_claimed());
}

#[test]
fn a_recycled_frame_is_refused_as_recycled_in_the_words_it_always_had() {
    let (tables, engine_side, pool) = a_table_and_its_engine_side();
    tables.note_a_pooled_frame(the_frame(pool, 3, 5));
    engine_side.rows()[3].publish_generation(6);

    let refused = tables
        .claim_the_frame_named_refusing_a_recycled_one("slot-d#5")
        .err()
        .expect("the recycled frame is refused");
    let words = "frame \"slot-d#5\" was recycled: its slot publishes generation 6, and a \
                 published frame is never answered with newer pixels";
    assert_eq!(
        refused,
        GpuPoolFrameHoldRefusal::Recycled(words.to_string())
    );
    assert_eq!(refused.to_string(), words);
    assert_eq!(String::from(refused), words);
}

#[test]
fn a_frame_older_than_one_already_taken_in_over_its_slot_is_refused_as_recycled() {
    let (tables, engine_side, pool) = a_table_and_its_engine_side();
    engine_side.rows()[3].publish_generation(6);
    tables.note_a_pooled_frame(the_frame(pool, 3, 6));
    tables.note_a_pooled_frame(the_frame(pool, 3, 5));

    assert_eq!(
        tables
            .claim_the_frame_named_refusing_a_recycled_one("slot-d#5")
            .err(),
        Some(GpuPoolFrameHoldRefusal::Recycled(
            "frame \"slot-d#5\" was recycled: its slot already published generation 6, and \
             a published frame is never answered with newer pixels"
                .to_string()
        ))
    );
    assert!(!engine_side.rows()[3].is_claimed());
}

#[test]
fn a_frame_no_table_covers_is_left_to_a_checkout() {
    let (tables, _engine_side, pool) = a_table_and_its_engine_side();
    assert!(tables.note_a_pooled_frame(the_frame(pool, 9, 1)).is_none());
    assert!(!tables.knows_the_slot_of(&the_frame(pool, 9, 1)));

    assert!(matches!(
        tables.claim_the_frame_named("slot-z#1"),
        GpuPoolFrameClaimAttemptOfThisImporter::NotInAClaimTable
    ));
    assert!(matches!(
        tables.claim_the_frame_named("slot-d#4"),
        GpuPoolFrameClaimAttemptOfThisImporter::NotInAClaimTable
    ));
}

#[test]
fn a_run_stamps_its_layout_on_the_acquired_frame_it_bound() {
    let tables = GpuPoolClaimTablesOfThisImporter::default();
    tables.note_an_acquired_pooled_frame("slot-a#2", the_frame([1u8; 16], 0, 2));

    tables.note_the_layout_a_run_left("slot-a#2", 1);
    tables.note_the_layout_a_run_left("slot-a#1", 7);

    assert_eq!(
        tables
            .descriptor_of_the_frame_named("slot-a#2")
            .map(|frame| frame.image_layout),
        Some(1)
    );
    assert!(tables.descriptor_of_the_frame_named("slot-a#1").is_none());
}

#[test]
fn a_run_stamps_the_timeline_value_it_signals_on_the_acquired_frame_it_wrote() {
    let tables = GpuPoolClaimTablesOfThisImporter::default();
    tables.note_an_acquired_pooled_frame("slot-a#2", the_frame([1u8; 16], 0, 2));

    tables.note_the_timeline_value_a_run_signals("slot-a#2", 11);
    tables.note_the_timeline_value_a_run_signals("slot-a#1", 4);

    assert_eq!(
        tables
            .descriptor_of_the_frame_named("slot-a#2")
            .map(|frame| frame.timeline_value),
        Some(11)
    );
}

/// Replies of runs on two threads are noted in either order; the frame
/// carries the later run's value, the larger, whichever is noted last.
#[test]
fn a_run_noted_after_a_later_one_never_lowers_the_value_the_frame_carries() {
    let tables = GpuPoolClaimTablesOfThisImporter::default();
    tables.note_an_acquired_pooled_frame("slot-a#2", the_frame([1u8; 16], 0, 2));

    tables.note_the_timeline_value_a_run_signals("slot-a#2", 12);
    tables.note_the_timeline_value_a_run_signals("slot-a#2", 11);

    assert_eq!(
        tables
            .descriptor_of_the_frame_named("slot-a#2")
            .map(|frame| frame.timeline_value),
        Some(12)
    );
}

#[test]
fn noting_an_acquired_frame_again_keeps_what_a_run_stamped_on_it() {
    let tables = GpuPoolClaimTablesOfThisImporter::default();
    tables.note_an_acquired_pooled_frame("slot-a#2", the_frame([1u8; 16], 0, 2));
    tables.note_the_layout_a_run_left("slot-a#2", 5);
    tables.note_the_timeline_value_a_run_signals("slot-a#2", 17);

    tables.note_an_acquired_pooled_frame("slot-a#2", the_frame([1u8; 16], 0, 2));

    assert_eq!(
        tables
            .descriptor_of_the_frame_named("slot-a#2")
            .map(|frame| (frame.image_layout, frame.timeline_value)),
        Some((5, 17))
    );

    tables.note_an_acquired_pooled_frame("slot-a#3", the_frame([1u8; 16], 0, 3));
    assert_eq!(
        tables
            .descriptor_of_the_frame_named("slot-a#3")
            .map(|frame| (frame.image_layout, frame.timeline_value)),
        Some((0, 0)),
        "a newer frame of the slot starts from what its acquire answered"
    );
}

#[test]
fn a_delayed_older_frame_of_a_slot_never_replaces_the_newer_one_read() {
    let (tables, _engine_side, pool) = a_table_and_its_engine_side();
    tables.note_a_pooled_frame(the_frame(pool, 3, 6));

    tables.note_a_pooled_frame(the_frame(pool, 3, 5));

    assert!(tables.descriptor_of_the_frame_named("slot-d#6").is_some());
    assert!(tables.descriptor_of_the_frame_named("slot-d#5").is_none());
}

#[test]
fn a_frame_a_message_brought_names_the_tick_it_was_written_on() {
    let (tables, _engine_side, pool) = a_table_and_its_engine_side();
    let tick_that_brought = |published_frame_id| {
        tables
            .beat_of_the_message_that_brought(published_frame_id)
            .map(|written| written.tick)
    };
    tables.note_a_pooled_frame(the_frame(pool, 3, 6));
    assert_eq!(
        tick_that_brought("slot-d#6"),
        None,
        "no message brought it yet"
    );

    tables.note_the_message_that_brought_a_frame(&the_frame(pool, 3, 6), Some(40));
    assert_eq!(tick_that_brought("slot-d#6"), Some(Some(40)));
    let number = || tables.number_of_the_message_that_brought("slot-d#6");
    let first = number();
    assert!(first.is_some_and(|first| first > 0) && number() == first);
    tables.note_the_message_that_brought_a_frame(&the_frame(pool, 3, 6), Some(40));
    assert!(
        number() > first,
        "the frame sent again is another message's"
    );
    tables.note_a_brought_frame_is_written_here("slot-d#5");
    assert!(number() > first, "an older frame of the slot is written");
    tables.note_a_brought_frame_is_written_here("slot-d#6");
    assert_eq!(number(), None, "this importer wrote it since");
    tables.note_a_brought_frame_is_written_here("slot-e#6");
    assert_eq!(
        tables.writes_of_brought_frames(),
        2,
        "each frame written of a slot a message brought one of, and no other"
    );
    assert_eq!(
        tick_that_brought("slot-d#7"),
        None,
        "another frame of the slot is not the one the message brought"
    );

    tables.note_the_message_that_brought_a_frame(&the_frame(pool, 3, 7), None);
    assert_eq!(
        tick_that_brought("slot-d#7"),
        Some(None),
        "a message written on no tick"
    );
}

/// Red with a frame's own tick alone kept: a link back to a node earlier in
/// the graph always brings the tick before, as a slower node's last does.
#[test]
fn a_frame_follows_the_tick_before_where_the_pool_s_last_message_was_written_on_it() {
    let (tables, _engine_side, pool) = a_table_and_its_engine_side();
    let follows = |generation: u64, tick| {
        let frame = the_frame(pool, 3, generation);
        tables.note_a_pooled_frame(frame);
        tables.note_the_message_that_brought_a_frame(&frame, tick);
        tables
            .beat_of_the_message_that_brought(&format!("slot-d#{generation}"))
            .expect("a message brought it")
            .follows_the_tick_before
    };
    assert!(!follows(6, Some(40)), "nothing came before it");
    assert!(follows(7, Some(41)));
    assert!(follows(8, Some(41)), "another frame of the same tick");
    assert!(
        !follows(9, Some(43)),
        "a tick of the beat went by without one"
    );
    assert!(!follows(10, None), "written on no tick");
    assert!(
        follows(11, Some(44)),
        "a frame written on no tick came between"
    );
}

/// Two links bring one pool's frames, one of them ticks behind the other.
///
/// Fail-without-fix: go by the message that came last over either link,
/// and a node writing every tick passes for one on another rate.
#[test]
fn two_links_ticks_apart_leave_a_pool_written_every_tick_so() {
    let (tables, _engine_side, pool) = a_table_and_its_engine_side();
    let mut generation = 5;
    let mut follows = |tick| {
        generation += 1;
        let frame = the_frame(pool, 3, generation);
        tables.note_a_pooled_frame(frame);
        tables.note_the_message_that_brought_a_frame(&frame, Some(tick));
        tables
            .beat_of_the_message_that_brought(&format!("slot-d#{generation}"))
            .expect("a message brought it")
            .follows_the_tick_before
    };
    for (nth, ticks_behind) in [1, 8, 15, 16, 40].into_iter().enumerate() {
        let first = 1_000 * (nth as i64 + 1);
        follows(first);
        follows(first - ticks_behind);
        for newest in first + 1..first + 60 {
            assert!(follows(newest), "the link ahead, on tick {newest}");
            assert!(
                follows(newest - ticks_behind),
                "the link {ticks_behind} behind, on tick {newest}"
            );
        }
    }
    for a_slower_tick in [9_000, 9_004, 9_004, 9_008] {
        assert!(!follows(a_slower_tick), "written every fourth tick");
    }
}

/// A connection to no service, for what makes no request.
#[cfg(any(target_os = "linux", target_os = "windows"))]
fn a_connection_to_no_service() -> SurfaceShareConnectionOfThisImporter<()> {
    SurfaceShareConnectionOfThisImporter::new("no-such-surface-share-service".into())
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
#[test]
fn a_frame_known_by_its_name_alone_is_claimed_and_never_noted_as_read() {
    let (tables, engine_side, pool) = a_table_and_its_engine_side();
    let connection = a_connection_to_no_service();
    engine_side.rows()[3].publish_generation(5);

    assert_eq!(
        tables.descriptor_of_a_frame_known_by_its_name_alone("slot-d#5", &connection),
        Some(the_frame(pool, 3, 5))
    );
    let claim = tables
        .claim_a_frame_known_by_its_name_alone("slot-d#5", &connection)
        .unwrap()
        .expect("the table handed over covers the frame");
    assert!(engine_side.rows()[3].is_claimed());
    assert!(
        tables.descriptor_of_the_frame_named("slot-d#5").is_none()
            && tables.live_claim_of("slot-d#5").is_none(),
        "a CPU import of the frame still checks it out, which waits for its writes"
    );
    drop(claim);
    assert!(!engine_side.rows()[3].is_claimed());
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
#[test]
fn a_frame_known_by_its_name_alone_is_refused_once_recycled_and_left_to_a_checkout_before() {
    let (tables, engine_side, _pool) = a_table_and_its_engine_side();
    let connection = a_connection_to_no_service();
    engine_side.rows()[3].publish_generation(6);

    assert!(matches!(
        tables.claim_a_frame_known_by_its_name_alone("slot-d#5", &connection),
        Err(GpuPoolFrameHoldRefusal::Recycled(words)) if words.contains("publishes generation 6")
    ));
    for held_by_a_checkout in ["slot-d#7", "slot-of-no-pool#1", "not-a-published-frame"] {
        assert!(
            tables
                .claim_a_frame_known_by_its_name_alone(held_by_a_checkout, &connection)
                .unwrap()
                .is_none(),
            "{held_by_a_checkout}"
        );
    }
    assert!(!engine_side.rows()[3].is_claimed());
}
