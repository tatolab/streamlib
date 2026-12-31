// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use streamlib_ipc_types::{
    BlocksAndValuesOfOneNameBoardEntry, HelperProcessStepProgressBoardEntry,
    RunsOfANodeBySecondBoardEntry,
};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    ElapsedTimesOnTheWire, NodeGraphicsPassOnTheWire, NodeGraphicsTimeOnTheWire,
    NodeMetricsOnTheWire, NodeTimingOnTheWire,
};

use super::node_timings::average_of_each_name_in_the_newest_second_ended_by;
use super::{
    FunctionNodePromotionOutOfItsReadersIslands, GraphRenders, GraphicsTimeMeasuredOfANode,
    GraphicsTimeOfANode, NodeTimingsReportedInThisProcess, TimesOverTheLastSeconds,
};
use crate::core::execution::ProcessExecution;
use crate::core::json_schema::GraphNodeComponentsOnTheWire;
use crate::core::media_clock::MediaClock;
use crate::iceoryx2::{
    BagCountsByOutputPort, DiscardedSampleCountsByInboundLink, DroppedBagCountsByInboundLink,
    HelperPlacedNodeLossCounts, NodeLossCountSnapshot,
};

#[derive(Default, Clone)]
pub struct NodeMetrics {
    /// Frames per second throughput.
    pub throughput_fps: f64,
    /// 50th percentile latency in milliseconds.
    pub latency_p50_ms: f64,
    /// 99th percentile latency in milliseconds.
    pub latency_p99_ms: f64,
    /// Total frames processed.
    pub frames_processed: u64,
    pub loss_counts: NodeLossCounts,
    /// Whether a link or a helper spawn has noted `loss_counts`; until one
    /// does they are the default, empty counts.
    pub loss_counts_noted: bool,
    /// The timings a node in this process reports onto; `None` for a node its
    /// helper process hosts, whose timings are read off its helper's board.
    pub timings_reported_in_this_process: Option<Arc<NodeTimingsReportedInThisProcess>>,
    /// How long the graphics card took over what the node submits.
    pub graphics_time: Arc<GraphicsTimeMeasuredOfANode>,
    /// How its thread runs it: by a scheduling loop, which times each run, or on its own; `None`
    /// before its thread started.
    pub execution: Option<ProcessExecution>,
    /// What moved this function node out of its readers' islands into a
    /// process of its own; `None` for every node never moved.
    pub promotion_out_of_its_readers_islands: Option<FunctionNodePromotionOutOfItsReadersIslands>,
}

#[derive(Clone)]
pub enum NodeLossCounts {
    /// Counted by ports in this process.
    CountedByPortsInThisProcess(LossCountsOfPortsInThisProcess),
    CountedInItsHelperProcess(Arc<HelperPlacedNodeLossCounts>),
}

impl Default for NodeLossCounts {
    fn default() -> Self {
        Self::CountedByPortsInThisProcess(LossCountsOfPortsInThisProcess::default())
    }
}

#[derive(Default, Clone)]
pub struct LossCountsOfPortsInThisProcess {
    pub dropped_bag_counts_by_inbound_link: Arc<DroppedBagCountsByInboundLink>,
    pub discarded_sample_counts_by_inbound_link: Arc<DiscardedSampleCountsByInboundLink>,
    pub bag_counts_by_output_port: Arc<BagCountsByOutputPort>,
}

impl NodeLossCounts {
    /// Every count as it stands right now.
    pub fn loss_count_snapshot(&self) -> NodeLossCountSnapshot {
        match self {
            Self::CountedByPortsInThisProcess(counted_here) => NodeLossCountSnapshot {
                dropped_bags_by_inbound_link: counted_here
                    .dropped_bag_counts_by_inbound_link
                    .dropped_bag_count_snapshot_by_inbound_link(),
                taken_bags_by_inbound_link: counted_here
                    .dropped_bag_counts_by_inbound_link
                    .taken_bag_count_snapshot_by_inbound_link(),
                discarded_samples_by_inbound_link: counted_here
                    .discarded_sample_counts_by_inbound_link
                    .discarded_sample_count_snapshot_by_inbound_link(),
                refused_bags_by_output_port: counted_here
                    .bag_counts_by_output_port
                    .refused_bag_count_snapshot_by_output_port(),
                written_bags_by_output_port: counted_here
                    .bag_counts_by_output_port
                    .written_bag_count_snapshot_by_output_port(),
                given_up_groups_by_output_port: counted_here
                    .bag_counts_by_output_port
                    .given_up_group_count_snapshot_by_output_port(),
                messages_by_inbound_link: counted_here
                    .dropped_bag_counts_by_inbound_link
                    .messages_by_inbound_link(),
                numbering_by_output_port: counted_here
                    .bag_counts_by_output_port
                    .numbering_by_output_port(),
            },
            Self::CountedInItsHelperProcess(helper_placed) => helper_placed.loss_count_snapshot(),
        }
    }

    pub fn step_progress_its_helper_process_wrote(
        &self,
    ) -> Option<HelperProcessStepProgressBoardEntry> {
        match self {
            Self::CountedByPortsInThisProcess(_) => None,
            Self::CountedInItsHelperProcess(helper_placed) => {
                helper_placed.step_progress_its_helper_wrote()
            }
        }
    }

    /// Every inbound link's dropped bags summed.
    pub fn total_dropped_bag_count(&self) -> u64 {
        match self {
            Self::CountedByPortsInThisProcess(counted_here) => counted_here
                .dropped_bag_counts_by_inbound_link
                .total_dropped_bag_count(),
            Self::CountedInItsHelperProcess(helper_placed) => {
                helper_placed.total_dropped_bag_count()
            }
        }
    }
}

impl NodeMetrics {
    pub fn total_dropped_bag_count(&self) -> u64 {
        self.loss_counts.total_dropped_bag_count()
    }

    /// The node's runs in each of the last seconds; `None` before its thread or its helper runs it.
    pub(crate) fn runs_by_second(&self) -> Option<RunsOfANodeBySecondBoardEntry> {
        match &self.loss_counts {
            NodeLossCounts::CountedInItsHelperProcess(helper_placed) => {
                helper_placed.runs_its_helper_counted_by_second()
            }
            NodeLossCounts::CountedByPortsInThisProcess(_) => self
                .timings_reported_in_this_process
                .as_ref()
                .map(|timings| timings.runs_by_second()),
        }
    }

    /// What the node's blocks, timings and values of each name came to, in the order it first gave
    /// each name.
    pub(crate) fn blocks_and_values_of_each_name(&self) -> Vec<BlocksAndValuesOfOneNameBoardEntry> {
        match &self.loss_counts {
            NodeLossCounts::CountedInItsHelperProcess(helper_placed) => {
                helper_placed.blocks_and_values_of_each_name()
            }
            NodeLossCounts::CountedByPortsInThisProcess(_) => self
                .timings_reported_in_this_process
                .as_ref()
                .map(|timings| timings.blocks_and_values.of_each_name())
                .unwrap_or_default(),
        }
    }

    /// The average of each name the node timed blocks or reported timings under over the last
    /// second, in the order it first gave each; empty once it stops.
    pub fn node_timings(&self) -> Vec<(String, f64)> {
        average_of_each_name_in_the_newest_second_ended_by(
            MediaClock::now().as_nanos() as u64,
            &self.blocks_and_values_of_each_name(),
        )
    }
}

impl GraphRenders<GraphNodeComponentsOnTheWire> for NodeMetrics {
    fn render_onto(&self, components: &mut GraphNodeComponentsOnTheWire) {
        // One snapshot for every key: taken apart, an eviction landing between them renders a
        // total smaller than the per-link counts it claims to be the sum of.
        let NodeLossCountSnapshot {
            dropped_bags_by_inbound_link,
            taken_bags_by_inbound_link: _,
            discarded_samples_by_inbound_link,
            refused_bags_by_output_port,
            written_bags_by_output_port,
            given_up_groups_by_output_port,
            messages_by_inbound_link: _,
            numbering_by_output_port: _,
        } = self.loss_counts.loss_count_snapshot();
        components.metrics = Some(NodeMetricsOnTheWire {
            frames_dropped: dropped_bags_by_inbound_link.values().sum(),
            dropped_bags_by_link: dropped_bags_by_inbound_link,
            refused_bags_by_output_port,
            written_bags_by_output_port,
            discarded_samples_by_link: discarded_samples_by_inbound_link,
            given_up_groups_by_output_port,
            promoted_out_of_its_readers_islands: self
                .promotion_out_of_its_readers_islands
                .as_ref()
                .map(FunctionNodePromotionOutOfItsReadersIslands::rendered),
            timings: self
                .node_timings()
                .into_iter()
                .map(|(name, average_ms)| NodeTimingOnTheWire { name, average_ms })
                .collect(),
            graphics_time: self.graphics_time.graphics_time().map(on_the_wire),
        });
    }
}

fn on_the_wire(graphics_time: GraphicsTimeOfANode) -> NodeGraphicsTimeOnTheWire {
    NodeGraphicsTimeOnTheWire {
        each_frame: elapsed_times_on_the_wire(graphics_time.each_frame),
        passes: graphics_time
            .passes
            .into_iter()
            .map(|(name, times)| NodeGraphicsPassOnTheWire {
                name,
                times: elapsed_times_on_the_wire(times),
            })
            .collect(),
    }
}

fn elapsed_times_on_the_wire(times: TimesOverTheLastSeconds) -> ElapsedTimesOnTheWire {
    ElapsedTimesOnTheWire {
        average_ms: times.average.as_secs_f64() * 1000.0,
        median_ms: times.median.as_secs_f64() * 1000.0,
        ninety_ninth_percentile_ms: times.ninety_ninth_percentile.as_secs_f64() * 1000.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::context::{GpuTimeOfAPass, PassListGpuTimes};
    use crate::core::performance_recording::tests::KeepsNothing;

    trait RenderedAsGraphAnswersIt {
        /// The node's `metrics`, as `graph` answers it.
        fn rendered_as_graph_answers_it(&self) -> serde_json::Value;
    }

    impl RenderedAsGraphAnswersIt for NodeMetrics {
        fn rendered_as_graph_answers_it(&self) -> serde_json::Value {
            let mut components = GraphNodeComponentsOnTheWire::default();
            self.render_onto(&mut components);
            serde_json::to_value(components.metrics).unwrap()
        }
    }

    fn metrics_counted_here(counted_here: LossCountsOfPortsInThisProcess) -> NodeMetrics {
        NodeMetrics {
            loss_counts: NodeLossCounts::CountedByPortsInThisProcess(counted_here),
            ..Default::default()
        }
    }

    #[test]
    fn a_nodes_metrics_render_every_inbound_links_losses_by_name() {
        let counts = Arc::new(DroppedBagCountsByInboundLink::default());
        let from_first_link = counts.counter_for_inbound_link("L-first");
        let from_second_link = counts.counter_for_inbound_link("L-second");
        for _ in 0..7 {
            from_first_link.record_one_dropped_bag();
        }
        from_second_link.record_one_dropped_bag();

        let rendered = metrics_counted_here(LossCountsOfPortsInThisProcess {
            dropped_bag_counts_by_inbound_link: counts,
            ..Default::default()
        })
        .rendered_as_graph_answers_it();

        assert_eq!(
            rendered,
            serde_json::json!({
                "frames_dropped": 8,
                "dropped_bags_by_link": { "L-first": 7, "L-second": 1 },
                "refused_bags_by_output_port": {},
                "written_bags_by_output_port": {}
            }),
            "the whole rendering, so no uncomputed field creeps back onto the wire as a zero"
        );
    }

    #[test]
    fn a_nodes_metrics_render_every_output_ports_refusals_beside_its_inbound_losses() {
        let bag_counts = Arc::new(BagCountsByOutputPort::default());
        let video = bag_counts.counters_for_output_port("video");
        let _ = bag_counts.counters_for_output_port("audio");
        video.record_one_refused_bag();
        video.record_one_refused_bag();

        let rendered = metrics_counted_here(LossCountsOfPortsInThisProcess {
            bag_counts_by_output_port: bag_counts,
            ..Default::default()
        })
        .rendered_as_graph_answers_it();

        assert_eq!(
            rendered,
            serde_json::json!({
                "frames_dropped": 0,
                "dropped_bags_by_link": {},
                "refused_bags_by_output_port": { "audio": 0, "video": 2 },
                "written_bags_by_output_port": { "audio": 0, "video": 0 }
            }),
            "refusals stay per output port and never enter the inbound bag total"
        );
    }

    #[test]
    fn a_nodes_metrics_render_every_output_ports_sent_bags_apart_from_its_refusals() {
        let bag_counts = Arc::new(BagCountsByOutputPort::default());
        let video = bag_counts.counters_for_output_port("video");
        let _ = bag_counts.counters_for_output_port("audio");
        for _ in 0..60 {
            video.record_one_written_bag();
        }

        let rendered = metrics_counted_here(LossCountsOfPortsInThisProcess {
            bag_counts_by_output_port: bag_counts,
            ..Default::default()
        })
        .rendered_as_graph_answers_it();

        assert_eq!(
            rendered,
            serde_json::json!({
                "frames_dropped": 0,
                "dropped_bags_by_link": {},
                "refused_bags_by_output_port": { "audio": 0, "video": 0 },
                "written_bags_by_output_port": { "audio": 0, "video": 60 }
            }),
            "a sent bag is counted per output port and is never a loss"
        );
    }

    /// Only an output port whose writer gave up a group upstream renders a
    /// given-up count, beside its refusals, and never in the inbound total.
    #[test]
    fn a_nodes_metrics_render_given_up_groups_only_for_output_ports_that_gave_one_up() {
        let bag_counts = Arc::new(BagCountsByOutputPort::default());
        let track = bag_counts.counters_for_output_port("track");
        let _ = bag_counts.counters_for_output_port("catalog");
        track.record_given_up_groups(3);

        let rendered = metrics_counted_here(LossCountsOfPortsInThisProcess {
            bag_counts_by_output_port: Arc::clone(&bag_counts),
            ..Default::default()
        })
        .rendered_as_graph_answers_it();
        assert_eq!(
            rendered,
            serde_json::json!({
                "frames_dropped": 0,
                "dropped_bags_by_link": {},
                "refused_bags_by_output_port": { "catalog": 0, "track": 0 },
                "written_bags_by_output_port": { "catalog": 0, "track": 0 },
                "given_up_groups_by_output_port": { "track": 3 }
            }),
        );

        let with_nothing_given_up = metrics_counted_here(LossCountsOfPortsInThisProcess {
            bag_counts_by_output_port: Arc::new(BagCountsByOutputPort::default()),
            ..Default::default()
        })
        .rendered_as_graph_answers_it();
        assert!(
            with_nothing_given_up
                .get("given_up_groups_by_output_port")
                .is_none(),
            "a node that never gave a group up has no count to render; got {with_nothing_given_up}"
        );
    }

    #[test]
    fn a_nodes_metrics_render_discarded_samples_only_for_links_into_windowed_ports() {
        let dropped = Arc::new(DroppedBagCountsByInboundLink::default());
        let _ = dropped.counter_for_inbound_link("L-windowed");
        let _ = dropped.counter_for_inbound_link("L-unwindowed");
        let discarded = Arc::new(DiscardedSampleCountsByInboundLink::default());
        discarded
            .counter_for_inbound_link("L-windowed")
            .record_discarded_samples(480);

        let rendered = metrics_counted_here(LossCountsOfPortsInThisProcess {
            dropped_bag_counts_by_inbound_link: Arc::clone(&dropped),
            discarded_sample_counts_by_inbound_link: discarded,
            ..Default::default()
        })
        .rendered_as_graph_answers_it();
        assert_eq!(
            rendered,
            serde_json::json!({
                "frames_dropped": 0,
                "dropped_bags_by_link": { "L-unwindowed": 0, "L-windowed": 0 },
                "discarded_samples_by_link": { "L-windowed": 480 },
                "refused_bags_by_output_port": {},
                "written_bags_by_output_port": {}
            }),
            "samples stay out of the bag total, and the unwindowed link carries none"
        );

        let with_no_windowed_link = metrics_counted_here(LossCountsOfPortsInThisProcess {
            dropped_bag_counts_by_inbound_link: dropped,
            ..Default::default()
        })
        .rendered_as_graph_answers_it();
        assert!(
            with_no_windowed_link
                .get("discarded_samples_by_link")
                .is_none(),
            "a node with no windowed link has no sample count to render; got \
             {with_no_windowed_link}"
        );
    }

    /// Fail-without-fix: leave the timings off the rendering, and a helper's
    /// node's frame and pass times never reach `graph`.
    #[test]
    fn a_helper_placed_nodes_metrics_render_its_timings_in_the_order_it_reported_them() {
        let (board, writer, _helper_node) =
            crate::iceoryx2::a_loss_count_board_and_its_helpers_writer_for_this_test_process(
                &[],
                &[],
            );
        let helper_placed = Arc::new(HelperPlacedNodeLossCounts::default());
        helper_placed.hold_the_board_of_this_spawn(board);
        let now = crate::core::media_clock::MediaClock::now().as_nanos() as u64;
        let a_second_ago = now - 1_000_000_000;
        writer
            .note_a_node_timing_at("frame", 8.5, a_second_ago)
            .unwrap();
        writer
            .note_a_node_timing_at("color", 4.25, a_second_ago)
            .unwrap();
        writer.write_what_each_name_came_to();

        let rendered = NodeMetrics {
            loss_counts: NodeLossCounts::CountedInItsHelperProcess(helper_placed),
            ..Default::default()
        }
        .rendered_as_graph_answers_it();

        assert_eq!(
            rendered["timings"],
            serde_json::json!([
                { "name": "frame", "average_ms": 8.5 },
                { "name": "color", "average_ms": 4.25 }
            ]),
        );
    }

    /// Fail-without-fix: leave the graphics time off the rendering, and a node that reports nothing
    /// shows none.
    #[test]
    fn a_nodes_metrics_render_the_graphics_time_the_engine_measured() {
        let metrics = NodeMetrics::default();
        let two_milliseconds = std::time::Duration::from_millis(2);
        metrics.graphics_time.note_a_completed_list(
            None,
            &PassListGpuTimes {
                gpu_time_of_each_pass: Some(vec![GpuTimeOfAPass {
                    place: 0,
                    name: "layers 0 to 3".to_owned(),
                    time: two_milliseconds,
                }]),
                gpu_execution: Some(two_milliseconds * 2),
            },
        );

        let graphics_time = &metrics.rendered_as_graph_answers_it()["graphics_time"];

        assert_eq!(graphics_time["each_frame"]["average_ms"], 4.0);
        assert_eq!(graphics_time["passes"][0]["name"], "layers 0 to 3");
        assert_eq!(graphics_time["passes"][0]["times"]["average_ms"], 2.0);
    }

    /// Fail-without-fix: render only a helper's timings, and a node in this
    /// process reports into nothing `graph` shows.
    #[test]
    fn a_node_in_this_process_renders_the_timings_it_reported() {
        let timings = Arc::new(NodeTimingsReportedInThisProcess::default());
        let now = crate::core::media_clock::MediaClock::now().as_nanos() as u64;
        for milliseconds in [2.0, 4.0] {
            timings
                .blocks_and_values
                .add_a_time_the_node_reports(
                    "frame",
                    milliseconds,
                    now - 1_000_000_000,
                    &KeepsNothing,
                )
                .unwrap();
        }

        let rendered = NodeMetrics {
            timings_reported_in_this_process: Some(timings),
            ..Default::default()
        }
        .rendered_as_graph_answers_it();

        assert_eq!(
            rendered["timings"],
            serde_json::json!([{ "name": "frame", "average_ms": 3.0 }]),
        );
    }

    #[test]
    fn a_node_that_has_lost_nothing_says_so_rather_than_staying_silent() {
        let counts = Arc::new(DroppedBagCountsByInboundLink::default());
        let _ = counts.counter_for_inbound_link("L-healthy");

        let rendered = metrics_counted_here(LossCountsOfPortsInThisProcess {
            dropped_bag_counts_by_inbound_link: counts,
            ..Default::default()
        })
        .rendered_as_graph_answers_it();

        assert_eq!(
            rendered,
            serde_json::json!({
                "frames_dropped": 0,
                "dropped_bags_by_link": { "L-healthy": 0 },
                "refused_bags_by_output_port": {},
                "written_bags_by_output_port": {}
            }),
        );
    }
}
