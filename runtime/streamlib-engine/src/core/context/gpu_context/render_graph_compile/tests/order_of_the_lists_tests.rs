// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The order the lists of one compile are submitted in, from what each of
//! their graphs reads and writes.

use streamlib_consumer_rhi::VulkanLayout;

use super::super::{
    AfterTheGraph, ReadsAndWritesOfAGraph, RenderGraphOfOneCompile, SubresourceState, TargetLoad,
    compile_the_render_graph, order_of_the_lists, order_of_the_lists_with_those_run_after,
};
use super::{color_image, draw};

/// A list sampling each image keyed in `only_read` as it draws into each image
/// keyed in `written`, which starts as `load` says.
fn a_list_writing(only_read: &[u64], written: &[u64], load: TargetLoad) -> RenderGraphOfOneCompile {
    let image = |key: &u64| {
        color_image(
            *key,
            "shared",
            SubresourceState::visible_to_every_later_command(
                VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
            ),
            AfterTheGraph::LeftForLaterReaders,
        )
    };
    let sampled: Vec<usize> = (written.len()..written.len() + only_read.len()).collect();
    RenderGraphOfOneCompile {
        resources: written.iter().chain(only_read).map(image).collect(),
        passes: (0..written.len())
            .map(|target| draw("a draw of the list", &sampled, target, load))
            .collect(),
    }
}

/// A list drawing into the image keyed `target` alone.
fn a_list(only_read: &[u64], target: u64, load: TargetLoad) -> RenderGraphOfOneCompile {
    a_list_writing(only_read, &[target], load)
}

/// What `told` makes of `lists`, compiled, by what each reads and writes.
fn told_what_each_touches<Told>(
    lists: &[RenderGraphOfOneCompile],
    told: impl FnOnce(&[Option<(&RenderGraphOfOneCompile, &ReadsAndWritesOfAGraph)>]) -> Told,
) -> Told {
    let compiled: Vec<_> = lists
        .iter()
        .map(|graph| compile_the_render_graph(graph).expect("each list compiles"))
        .collect();
    let touched: Vec<_> = lists
        .iter()
        .zip(&compiled)
        .map(|(graph, compiled)| Some((graph, &compiled.reads_and_writes)))
        .collect();
    told(&touched)
}

fn the_order_of(lists: &[RenderGraphOfOneCompile]) -> Vec<usize> {
    told_what_each_touches(lists, order_of_the_lists)
}

/// The order of `lists`, those at the places `left` left until the rest are
/// submitted, with the places of the lists run after one of them.
fn the_order_leaving(
    lists: &[RenderGraphOfOneCompile],
    left: &[usize],
) -> (Vec<usize>, Vec<usize>) {
    told_what_each_touches(lists, |touched| {
        order_of_the_lists_with_those_run_after(touched, left, &[])
    })
}

/// Fail-without-fix: keep the order given, and a reader runs ahead of the
/// list writing what it reads.
#[test]
fn a_list_runs_after_the_list_writing_what_it_reads() {
    let the_last_of_a_chain = a_list(&[2], 3, TargetLoad::Clear);
    let the_middle = a_list(&[1], 2, TargetLoad::Clear);
    let the_first = a_list(&[], 1, TargetLoad::Clear);
    assert_eq!(
        the_order_of(&[the_last_of_a_chain, the_middle, the_first]),
        [2, 1, 0]
    );
}

#[test]
fn lists_reading_nothing_another_writes_keep_the_order_given() {
    let lists = [
        a_list(&[9], 1, TargetLoad::Clear),
        a_list(&[9], 2, TargetLoad::Clear),
        a_list(&[], 3, TargetLoad::Clear),
    ];
    assert_eq!(the_order_of(&lists), [0, 1, 2]);
}

/// Fail-without-fix: count a target drawn over as read, and the list clearing
/// it runs ahead of the one that drew over what was there.
#[test]
fn two_lists_writing_one_image_keep_the_order_given() {
    let draws_over = a_list(&[], 1, TargetLoad::Keep);
    let clears = a_list(&[], 1, TargetLoad::Clear);
    assert_eq!(the_order_of(&[draws_over.clone(), clears.clone()]), [0, 1]);
    assert_eq!(the_order_of(&[clears, draws_over]), [0, 1]);
}

const X: u64 = 1;
const Y: u64 = 2;

/// Fail-without-fix: order a reader after its writer alone, and the second
/// writer of X, free to run at once, runs ahead of the first, which waits for
/// Y: X is left as the first drew it.
#[test]
fn a_writer_that_waits_for_what_it_reads_holds_a_later_writer_back() {
    let reads_y_writes_x = a_list(&[Y], X, TargetLoad::Clear);
    let writes_x = a_list(&[], X, TargetLoad::Clear);
    let writes_y = a_list(&[], Y, TargetLoad::Clear);
    assert_eq!(
        the_order_of(&[reads_y_writes_x, writes_x, writes_y]),
        [2, 0, 1]
    );
}

/// Fail-without-fix: let the order of two writers give way to a read, and X
/// is left as the first list drew it.
#[test]
fn a_list_reads_what_was_there_before_rather_than_write_after_a_later_writer() {
    let reads_y_writes_x = a_list(&[Y], X, TargetLoad::Clear);
    let writes_both = a_list_writing(&[], &[X, Y], TargetLoad::Clear);
    assert_eq!(the_order_of(&[reads_y_writes_x, writes_both]), [0, 1]);
}

#[test]
fn lists_reading_what_each_other_writes_run_from_the_first() {
    let lists = [
        a_list(&[3], 1, TargetLoad::Clear),
        a_list(&[1], 2, TargetLoad::Clear),
        a_list(&[2], 3, TargetLoad::Clear),
    ];
    assert_eq!(the_order_of(&lists), [0, 1, 2]);
}

/// Fail-without-fix: break a ring at the first list left, whether or not it is
/// on the ring, and the reader of the ring runs ahead of both its writers.
#[test]
fn a_list_reading_what_lists_in_a_ring_write_runs_after_them() {
    const PICTURE: u64 = 3;
    let in_a_ring = [
        a_list(&[Y], X, TargetLoad::Clear),
        a_list(&[X], Y, TargetLoad::Clear),
    ];
    let with_a_reader_of = |only_read: &[u64]| {
        let [one, other] = in_a_ring.clone();
        [a_list(only_read, PICTURE, TargetLoad::Clear), one, other]
    };
    assert_eq!(the_order_of(&with_a_reader_of(&[X, Y])), [1, 2, 0]);
    // Of X alone it runs as soon as X is written, ahead of the ring's other.
    assert_eq!(the_order_of(&with_a_reader_of(&[X])), [1, 0, 2]);
}

/// What a list does to each surface of a small set.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Does {
    Nothing,
    OnlyReads,
    Writes,
}

/// Every way a list can touch `surfaces` surfaces.
fn every_way_to_touch(surfaces: u32) -> Vec<Vec<Does>> {
    (0..3_usize.pow(surfaces))
        .map(|way| {
            (0..surfaces)
                .map(|surface| match way / 3_usize.pow(surface) % 3 {
                    0 => Does::Nothing,
                    1 => Does::OnlyReads,
                    _ => Does::Writes,
                })
                .collect()
        })
        .collect()
}

/// Every order of `count` lists, the lower places first.
fn every_order_of(count: usize) -> Vec<Vec<usize>> {
    if count == 0 {
        return vec![Vec::new()];
    }
    let shorter = every_order_of(count - 1);
    (0..count)
        .flat_map(|first| {
            shorter.iter().map(move |rest| {
                std::iter::once(first)
                    .chain(
                        rest.iter()
                            .map(|&place| place + usize::from(place >= first)),
                    )
                    .collect()
            })
        })
        .collect()
}

/// Check the order of every set of `count` lists over `surfaces` surfaces
/// against every order there is.
fn check_every_set_of_lists(count: usize, surfaces: u32) {
    let ways = every_way_to_touch(surfaces);
    // Each list writes a picture of its own too, so none is without a pass.
    let compiled: Vec<Vec<_>> = (0..count)
        .map(|list| {
            ways.iter()
                .map(|way| {
                    let touched_by = |what: Does| {
                        (0..u64::from(surfaces)).filter(move |&key| way[key as usize] == what)
                    };
                    let only_read: Vec<u64> = touched_by(Does::OnlyReads).collect();
                    let written: Vec<u64> = touched_by(Does::Writes)
                        .chain([u64::from(surfaces) + list as u64])
                        .collect();
                    let graph = a_list_writing(&only_read, &written, TargetLoad::Clear);
                    let compiled = compile_the_render_graph(&graph).expect("each list compiles");
                    (graph, compiled)
                })
                .collect()
        })
        .collect();
    let orders = every_order_of(count);
    let mut rings = 0;
    for set in 0..ways.len().pow(count as u32) {
        let way_of = |list: usize| set / ways.len().pow(list as u32) % ways.len();
        let shares = |one: usize, does: Does, other: usize, other_does: Does| {
            (0..surfaces as usize).any(|surface| {
                ways[way_of(one)][surface] == does && ways[way_of(other)][surface] == other_does
            })
        };
        // Each pair is a list and one it runs after.
        let pairs = || (0..count).flat_map(|one| (0..count).map(move |other| (one, other)));
        let writers: Vec<_> = pairs()
            .filter(|&(later, earlier)| {
                earlier < later && shares(later, Does::Writes, earlier, Does::Writes)
            })
            .collect();
        let reads: Vec<_> = pairs()
            .filter(|&(reader, writer)| shares(reader, Does::OnlyReads, writer, Does::Writes))
            .collect();
        let keeps = |order: &[usize], (after, before): (usize, usize)| {
            order.iter().position(|&list| list == after)
                > order.iter().position(|&list| list == before)
        };

        let touched: Vec<_> = (0..count)
            .map(|list| {
                let (graph, compiled) = &compiled[list][way_of(list)];
                Some((graph, &compiled.reads_and_writes))
            })
            .collect();
        let order = order_of_the_lists(&touched);
        let told = || {
            let named = |way: &[Does]| -> String {
                way.iter()
                    .map(|does| match does {
                        Does::Nothing => '-',
                        Does::OnlyReads => 'r',
                        Does::Writes => 'w',
                    })
                    .collect()
            };
            let ways: Vec<_> = (0..count).map(|list| named(&ways[way_of(list)])).collect();
            format!("{ways:?} ran as {order:?}")
        };

        let first_keeping_everything = orders
            .iter()
            .find(|order| writers.iter().chain(&reads).all(|&pair| keeps(order, pair)));
        if let Some(first) = first_keeping_everything {
            assert_eq!(&order, first, "{}", told());
            continue;
        }
        rings += 1;
        assert!(
            writers.iter().all(|&pair| keeps(&order, pair)),
            "{}",
            told()
        );
        let mut runs_after_in_turn = vec![vec![false; count]; count];
        for &(after, before) in writers.iter().chain(&reads) {
            runs_after_in_turn[after][before] = true;
        }
        for list in (0..count).rev() {
            // So far in turn only through lists given after this one: a read
            // of its own it gave up closes a ring it is given first of.
            for &(reader, writer) in reads.iter().filter(|(reader, _)| *reader == list) {
                assert!(
                    keeps(&order, (reader, writer))
                        || (writer > reader && runs_after_in_turn[writer][reader]),
                    "list {reader} gave up reading what {writer} writes, given first of no ring \
                     the two are on: {}",
                    told()
                );
            }
            for (after, before) in pairs() {
                runs_after_in_turn[after][before] |=
                    runs_after_in_turn[after][list] && runs_after_in_turn[list][before];
            }
        }
    }
    assert!(rings > 0, "some sets hold a ring");
}

/// Writers of one surface run in the order given in every set of lists, a
/// list runs ahead of a writer it reads from only where it is given first of
/// a ring the two are on, and without a ring the order is the first that
/// keeps them all.
#[test]
fn every_small_set_of_lists_runs_in_the_first_order_keeping_its_reads_and_writes() {
    check_every_set_of_lists(3, 3);
    check_every_set_of_lists(4, 2);
}

/// A list not recorded reads and writes nothing, and keeps its place.
#[test]
fn a_list_not_recorded_holds_no_other_back() {
    let reader = a_list(&[1], 2, TargetLoad::Clear);
    let writer = a_list(&[], 1, TargetLoad::Clear);
    let [reads, writes] = [&reader, &writer]
        .map(|graph| compile_the_render_graph(graph).expect("each list compiles"));
    assert_eq!(
        order_of_the_lists(&[
            Some((&reader, &reads.reads_and_writes)),
            None,
            Some((&writer, &writes.reads_and_writes)),
        ]),
        [1, 2, 0]
    );
}

/// Each list that runs after one left is named, directly or through a list
/// between, whether it reads what that one writes or writes over it; a list it
/// writes over, and one sharing nothing with it, are not.
///
/// Fail-without-fix: name none, and each is submitted ahead of the list left.
#[test]
fn every_list_run_after_one_left_is_named() {
    let lists = [
        a_list(&[1], 2, TargetLoad::Clear),
        a_list(&[], 1, TargetLoad::Clear),
        a_list(&[], 1, TargetLoad::Keep),
        a_list(&[2], 3, TargetLoad::Clear),
        a_list(&[], 4, TargetLoad::Clear),
    ];
    let order = vec![1, 2, 0, 3, 4];
    assert_eq!(the_order_leaving(&lists, &[2]), (order.clone(), vec![0, 3]));
    assert_eq!(
        the_order_leaving(&lists, &[1]),
        (order.clone(), vec![0, 2, 3])
    );
    assert_eq!(the_order_leaving(&lists, &[4]), (order, vec![]));
}

/// Two lists drawing through one transient, the first given reading what the
/// second writes: it runs after the second, the transient ordering neither.
///
/// Fail-without-fix: count the transient written by both, and the first given
/// runs first, reading what the second wrote the tick before.
#[test]
fn a_transient_two_lists_draw_through_orders_neither() {
    const THROUGH: u64 = 9;
    let drawing_through_it = |only_read: &[u64], target: u64| {
        let mut list = a_list_writing(only_read, &[THROUGH, target], TargetLoad::Clear);
        list.resources[0].after_the_graph = AfterTheGraph::HeldForThePassesAlone;
        let sampled: Vec<usize> = std::iter::once(0).chain(2..list.resources.len()).collect();
        list.passes[1] = draw("a draw through it", &sampled, 1, TargetLoad::Clear);
        list
    };
    let lists = [drawing_through_it(&[X], Y), drawing_through_it(&[], X)];
    assert_eq!(the_order_of(&lists), [1, 0]);
}

/// Two lists reading what each other writes, the first given left: it reads
/// what was there before, so the other still runs after it.
#[test]
fn the_rest_of_a_ring_whose_first_list_is_left_runs_after_it() {
    let lists = [
        a_list(&[2], 1, TargetLoad::Clear),
        a_list(&[1], 2, TargetLoad::Clear),
    ];
    assert_eq!(the_order_leaving(&lists, &[0]), (vec![0, 1], vec![1]));
}

/// Two lists read one image, and the one given first signals past the value
/// the other, left until the rest are submitted, reserved on it.
///
/// Fail-without-fix: order lists by their reads and writes alone, and the
/// first is submitted ahead of the value it signals past.
#[test]
fn a_list_signaling_past_a_value_a_list_left_reserved_runs_after_it() {
    let lists = [
        a_list(&[9], X, TargetLoad::Clear),
        a_list(&[9], Y, TargetLoad::Clear),
    ];
    let the_order = told_what_each_touches(&lists, |touched| {
        order_of_the_lists_with_those_run_after(touched, &[1], &[(0, 1)])
    });
    assert_eq!(the_order, (vec![1, 0], vec![0]));
}

/// Fail-without-fix: run the writer after the value its reader reserved, and
/// the reader reads what was there before it.
#[test]
fn a_list_left_still_runs_after_the_writer_of_what_it_reads() {
    let lists = [
        a_list(&[X], Y, TargetLoad::Clear),
        a_list(&[], X, TargetLoad::Clear),
    ];
    let the_order = told_what_each_touches(&lists, |touched| {
        order_of_the_lists_with_those_run_after(touched, &[0], &[(1, 0)])
    });
    assert_eq!(the_order, (vec![1, 0], Vec::new()));
}
