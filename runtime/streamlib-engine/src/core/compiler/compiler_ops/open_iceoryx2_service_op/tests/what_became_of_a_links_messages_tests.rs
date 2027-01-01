// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::graph::MessagesOfEachLinkOfAGraph;

fn a_link_read(tag: &str, delivery: DeliveryProfile) -> NativeLinkWiredForLossCounting {
    NativeLinkWiredForLossCounting::wire(
        tag,
        delivery.resolve(),
        crate::iceoryx2::TRUSTED_CHANNEL_CHUNK_CEILING_BYTES,
    )
}

impl NativeLinkWiredForLossCounting {
    /// `[sent, read, passed over, dropped, waiting]`, and how long ago the first drop was noticed.
    fn what_became_of_its_messages(&self) -> ([u64; 5], Option<u64>) {
        let mut link = Link::between(
            crate::core::graph::OutputLinkPortRef::new(self.source_id.clone(), "out1"),
            crate::core::graph::InputLinkPortRef::new(self.dest_id.clone(), "in1"),
        );
        link.id = self.link_id.clone();
        let messages = MessagesOfEachLinkOfAGraph::read_off(&self.graph)
            .of(&link)
            .expect("a link read from a channel says what became of its messages");
        (
            [
                messages.sent,
                messages.read,
                messages.passed_over,
                messages.dropped,
                messages.waiting,
            ],
            messages.first_drop_noticed_ms_ago,
        )
    }

    fn read_one(&self) {
        self.dest_input
            .read_raw("in1")
            .unwrap()
            .expect("a message waits");
    }
}

/// Fail-without-fix: count what a `newest` read drains as read, and a node reading 2 of 6
/// messages looks as if it read all 6.
#[test]
fn a_newest_read_reads_one_and_passes_over_the_rest() {
    let link = a_link_read("messages/newest", DeliveryProfile::Newest);
    assert_eq!(link.what_became_of_its_messages(), ([0; 5], None));
    link.write_bags(3);
    assert_eq!(link.what_became_of_its_messages().0, [3, 0, 0, 0, 3]);
    link.read_one();
    link.write_bags(3);
    link.read_one();
    link.write_bags(1);
    assert_eq!(link.what_became_of_its_messages(), ([7, 2, 4, 0, 1], None));
}

/// Fail-without-fix: leave what the ring overwrote on a `newest` link uncounted and the messages a
/// stalled reader missed are nowhere.
#[test]
fn what_a_stalled_newest_reader_never_received_is_passed_over() {
    let link = a_link_read("messages/newest-stalled", DeliveryProfile::Newest);
    link.write_bags(1);
    link.read_one();
    link.write_bags(100);
    link.read_one();
    assert_eq!(
        link.what_became_of_its_messages(),
        ([101, 2, 99, 0, 0], None)
    );
}

#[test]
fn an_ordered_reader_drops_what_its_ring_overwrote_before_its_first_read_and_after() {
    const BAGS_PAST_THE_RING: u64 = 6;
    let ring = DeliveryProfile::ORDERED_DEPTH as u64;
    let link = a_link_read("messages/ordered", DeliveryProfile::Ordered);

    link.write_bags((ring + BAGS_PAST_THE_RING) as usize);
    link.read_one();
    let (counts, first_drop_noticed_ms_ago) = link.what_became_of_its_messages();
    assert_eq!(
        counts,
        [
            ring + BAGS_PAST_THE_RING,
            1,
            0,
            BAGS_PAST_THE_RING,
            ring - 1
        ]
    );
    assert!(first_drop_noticed_ms_ago.is_some());

    link.write_bags((ring + BAGS_PAST_THE_RING) as usize);
    let (before_it_reads, _) = link.what_became_of_its_messages();
    assert_eq!(
        before_it_reads.iter().skip(1).sum::<u64>(),
        before_it_reads[0]
    );
    while link.dest_input.read_raw("in1").unwrap().is_some() {}
    let ([sent, read, passed_over, dropped, waiting], _) = link.what_became_of_its_messages();
    assert_eq!(sent, 2 * (ring + BAGS_PAST_THE_RING));
    assert_eq!((passed_over, waiting), (0, 0));
    assert_eq!(read + dropped, sent);
}

#[test]
fn a_message_its_reader_counted_lost_after_reading_it_is_dropped_and_not_read() {
    let link = a_link_read("messages/lost-after-reading", DeliveryProfile::Ordered);
    link.write_bags(2);
    link.read_one();
    link.read_one();
    link.dest_input
        .count_the_message_last_read_as_lost("in1")
        .unwrap();
    assert_eq!(link.what_became_of_its_messages().0, [2, 1, 0, 1, 0]);
}

/// Mental-revert: count a read without its content's time, and a wire carrying seconds-old frames
/// at full rate looks healthy.
#[test]
fn a_read_notes_when_it_read_and_the_time_its_content_is_stamped_with() {
    let link = a_link_read("messages/content-read", DeliveryProfile::Ordered);
    link.write_bags(3);
    let before_the_reads = crate::core::media_clock::MediaClock::now().as_nanos() as u64;
    for _ in 0..3 {
        link.read_one();
    }
    let messages = link
        .graph
        .traversal()
        .v(link.dest_id.clone())
        .first()
        .and_then(|node| node.get::<crate::core::graph::NodeMetrics>())
        .expect("the reader counts")
        .loss_counts
        .loss_count_snapshot()
        .messages_by_inbound_link;
    let last = messages[link.link_id.as_str()]
        .at_its_reader_now
        .content_read
        .latest_second
        .last;
    assert_eq!(last.content_time_ns, 2, "the third's stamp");
    assert!(last.read_at_monotonic_ns >= before_the_reads);
}

/// Mental-revert: tell a wire made again by how many readers it had before, which its unwiring
/// forgets, and the counts before and after are subtracted across a gap.
#[test]
fn a_wire_made_again_has_another_number() {
    use crate::core::compiler::compiler_ops::running_node_restart::{
        RunningNodesALiveEditRestarts, hold_each_link_to_wire_again_as_pending,
        unwire_each_link_of_the_nodes_restarted,
    };
    use crate::core::test_support::{MockInputOnlyNode, MockOutputOnlyNode};

    let mut graph = Graph::new();
    let source_id = add_mock_output_only(&mut graph);
    attach_mock_instance::<MockOutputOnlyNode::Node>(&mut graph, &source_id);
    let dest_id = add_mock_input_only(&mut graph);
    attach_mock_instance::<MockInputOnlyNode::Node>(&mut graph, &dest_id);
    let link_id = add_link_from_out1_to_in1(&mut graph, &source_id, &dest_id);
    let open = |graph: &mut Graph| {
        open_iceoryx2_service(graph, &link_id, &Iceoryx2Node::for_this_test_process())
            .expect("the link wires");
    };
    let number = |graph: &Graph| {
        let messages = MessagesOfEachLinkOfAGraph::read_off(graph);
        let link = graph.traversal().e(&link_id).first().expect("the link");
        messages.number_of_the_readers_now_of(link)
    };
    open(&mut graph);
    let made = number(&graph);
    assert_ne!(made, 0);
    assert_eq!(number(&graph), made);

    let restarted = RunningNodesALiveEditRestarts {
        nodes: vec![NodeRunId::from(source_id.as_str())],
        links: vec![link_id.clone()],
    };
    unwire_each_link_of_the_nodes_restarted(&mut graph, &restarted).expect("the link unwires");
    hold_each_link_to_wire_again_as_pending(&mut graph, &restarted, &restarted.links);
    attach_mock_instance::<MockOutputOnlyNode::Node>(&mut graph, &source_id);
    open(&mut graph);
    let made_again = number(&graph);
    assert_ne!(made_again, 0);
    assert_ne!(made_again, made);
}
