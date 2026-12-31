// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What each node and wire of a project did over the past hour, a point every ten seconds.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::time::Duration;

use parking_lot::Mutex;
use streamlib_ipc_types::{CountOfEachLengthOfTime, RunsOfANodeInOneSecond};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    EndOfAMeasuredWireOnTheWire, NodeOverThePastHourOnTheWire, PointsOfThePastHourOnTheWire,
    ReadPastHourToolResult, ValueOverThePastHourOnTheWire, WireCountsOfOneSecondOnTheWire,
    WireOverThePastHourOnTheWire,
};
use uuid::Uuid;

use super::{MeasuredOfOneSecond, NANOSECONDS_IN_A_SECOND, the_end_of_the_second_last_ended_by};
use crate::core::performance_recording::{
    PerformanceRecorderOfOneProject, PicturesFinishedSince, PicturesOfANodeToldSoFar,
};

const NANOSECONDS_OF_A_POINT: u64 = 10 * NANOSECONDS_IN_A_SECOND;

const KEPT_FOR_NS: u64 = Duration::from_secs(60 * 60).as_nanos() as u64;

/// The past hour of a project, kept across its loads.
#[derive(Debug, Default)]
pub(crate) struct PastHourOfOneProject {
    kept: Mutex<KeptOfThePastHour>,
}

/// One moment, on the clock time is measured on and on the one people read.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct MomentOfAMeasurement {
    pub(crate) monotonic_ns: u64,
    pub(crate) unix_ms: u64,
}

#[derive(Debug, Default)]
struct KeptOfThePastHour {
    /// Oldest first.
    points: VecDeque<PointOfThePastHour>,
    /// How many points came before the first of `points`.
    points_let_go_of: u32,
    under_way: Option<PointUnderWay>,
    /// When the last second counted ended.
    last_second_ended_at_ns: Option<u64>,
    ticks_skipped_for_the_graphics_card_so_far: u64,
    nodes: HashMap<Uuid, NodeOverThePastHour>,
    wires: HashMap<EndsOfAWire, WireOverThePastHour>,
}

#[derive(Debug, Clone, Copy)]
struct PointOfThePastHour {
    ended_at: MomentOfAMeasurement,
    seconds_measured: u32,
    ticks_skipped_for_the_graphics_card: u64,
}

/// The ten seconds the last second counted is of.
#[derive(Debug, Clone, Copy)]
struct PointUnderWay {
    ends_at_ns: u64,
    seconds_measured: u32,
    ticks_skipped_for_the_graphics_card: u64,
    last_counted_at: MomentOfAMeasurement,
}

/// A second to count.
#[derive(Debug, Clone, Copy)]
struct SecondCounted {
    ended_at_ns: u64,
    /// Whether the last counted is the second before it: what was sent and finished since is this
    /// one's.
    follows_the_last: bool,
}

/// What one node or wire did in each point it was there in, oldest first, each beside how many
/// points came before it of all there ever were.
#[derive(Debug)]
struct DidInEachPoint<Did>(VecDeque<(u32, Did)>);

impl<Did> Default for DidInEachPoint<Did> {
    fn default() -> Self {
        Self(VecDeque::new())
    }
}

impl<Did> DidInEachPoint<Did> {
    /// Let go of the points before the one of the number `first`; whether any is left.
    fn keeps_any_from(&mut self, first: u32) -> bool {
        let old = self.0.partition_point(|(point, _)| *point < first);
        self.0.drain(..old);
        !self.0.is_empty()
    }

    /// In each of `points` points from the one of the number `first`.
    fn in_the_points(&self, first: u32, points: usize) -> InEachPointKept<'_, Did> {
        let mut in_each_point = vec![None; points];
        for (point, did) in &self.0 {
            in_each_point[(point - first) as usize] = Some(did);
        }
        InEachPointKept(in_each_point)
    }
}

/// What one node or wire did in each point kept; `None` for one it was not there in.
struct InEachPointKept<'kept, Did>(Vec<Option<&'kept Did>>);

impl<Did> InEachPointKept<'_, Did> {
    fn counts(&self, count: impl Fn(&Did) -> u32) -> Vec<Option<u32>> {
        self.0.iter().map(|did| did.map(&count)).collect()
    }

    /// Each of `figure` to a thousandth.
    fn figures(&self, figure: impl Fn(&Did) -> FigureKept) -> Vec<Option<f64>> {
        self.0
            .iter()
            .map(|did| did.and_then(|did| figure(did).told()))
            .collect()
    }
}

/// A figure in four bytes; not a number for none.
#[derive(Debug, Clone, Copy)]
struct FigureKept(f32);

impl FigureKept {
    const NONE: Self = Self(f32::NAN);

    fn of(figure: Option<f64>) -> Self {
        figure.map_or(Self::NONE, |figure| Self(figure as f32))
    }

    /// To a thousandth.
    fn told(self) -> Option<f64> {
        (!self.0.is_nan()).then(|| (f64::from(self.0) * 1_000.0).round() / 1_000.0)
    }

    /// To all the digits it holds, and no more.
    fn told_whole(self) -> Option<f64> {
        (!self.0.is_nan()).then(|| {
            self.0
                .to_string()
                .parse()
                .unwrap_or_else(|_| f64::from(self.0))
        })
    }
}

/// How many times something took each length of time in one point.
#[derive(Debug, Default)]
struct LengthsOfTimeInAPoint {
    times: u64,
    longest_ns: u64,
    each_length: CountOfEachLengthOfTime,
}

impl LengthsOfTimeInAPoint {
    fn count(&mut self, ns: u64) {
        self.times += 1;
        self.longest_ns = self.longest_ns.max(ns);
        self.each_length.count(ns);
    }

    fn add_the_runs_of(&mut self, second: &RunsOfANodeInOneSecond) {
        self.times += second.runs;
        self.longest_ns = self.longest_ns.max(second.longest_ns);
        self.each_length.add(&second.count_of_each_length);
    }

    fn as_many_were_within(&self, percent: u64) -> FigureKept {
        self.milliseconds_of(
            CountOfEachLengthOfTime::nanoseconds_as_many_were_within([&self.each_length], percent)
                .min(self.longest_ns),
        )
    }

    fn longest(&self) -> FigureKept {
        self.milliseconds_of(self.longest_ns)
    }

    fn milliseconds_of(&self, ns: u64) -> FigureKept {
        FigureKept::of((self.times > 0).then_some(ns as f64 / 1_000_000.0))
    }
}

/// What a node did so far in the point under way.
#[derive(Debug, Default)]
struct NodeInThePointUnderWay {
    runs: LengthsOfTimeInAPoint,
    processor_time_ns: Option<u64>,
    graphics_ms: Option<f64>,
    ticks_skipped: u64,
    pictures: u32,
    gaps: LengthsOfTimeInAPoint,
}

/// What a node did in one point.
#[derive(Debug, Clone, Copy)]
struct NodeInOnePoint {
    runs: u32,
    median: FigureKept,
    ninety_ninth_percentile: FigureKept,
    longest: FigureKept,
    processor_a_second: FigureKept,
    graphics_a_second: FigureKept,
    ticks_skipped: u32,
    pictures: u32,
    median_gap: FigureKept,
    ninety_ninth_percentile_gap: FigureKept,
    longest_gap: FigureKept,
}

impl NodeInThePointUnderWay {
    fn as_the_point(&self, seconds_measured: u32) -> NodeInOnePoint {
        let a_second = |milliseconds: Option<f64>| {
            FigureKept::of(milliseconds.map(|all| all / f64::from(seconds_measured)))
        };
        NodeInOnePoint {
            runs: in_four_bytes(self.runs.times),
            median: self.runs.as_many_were_within(50),
            ninety_ninth_percentile: self.runs.as_many_were_within(99),
            longest: self.runs.longest(),
            processor_a_second: a_second(self.processor_time_ns.map(|ns| ns as f64 / 1_000_000.0)),
            graphics_a_second: a_second(self.graphics_ms),
            ticks_skipped: in_four_bytes(self.ticks_skipped),
            pictures: self.pictures,
            median_gap: self.gaps.as_many_were_within(50),
            ninety_ninth_percentile_gap: self.gaps.as_many_were_within(99),
            longest_gap: self.gaps.longest(),
        }
    }
}

#[derive(Debug, Default)]
struct NodeOverThePastHour {
    name: String,
    comp: Option<String>,
    points: DidInEachPoint<NodeInOnePoint>,
    /// Each value it reported, by its name.
    values: BTreeMap<String, ValueOverThePastHour>,
    under_way: Option<Box<NodeInThePointUnderWay>>,
    pictures_told_so_far: Option<PicturesOfANodeToldSoFar>,
    /// When its last picture was finished; `None` where the gap to the next is not to be told.
    last_picture_finished_at_ns: Option<u64>,
}

/// A value a node reports: the last of each point.
#[derive(Debug, Default)]
struct ValueOverThePastHour {
    points: DidInEachPoint<FigureKept>,
    under_way: Option<f64>,
}

impl NodeOverThePastHour {
    fn count_the_pictures(&mut self, second: SecondCounted, since: PicturesFinishedSince) {
        let PicturesFinishedSince {
            mut finished,
            starts_over,
            told_so_far,
        } = since;
        self.pictures_told_so_far = Some(told_so_far);
        let one_is_untimed = finished.untimed > 0;
        if starts_over || !second.follows_the_last {
            self.last_picture_finished_at_ns = None;
            let began_at_ns = second.ended_at_ns.saturating_sub(NANOSECONDS_IN_A_SECOND);
            finished
                .pictures
                .retain(|picture| picture.finished_at_ns >= began_at_ns);
            finished.untimed = 0;
        }
        let in_the_point = self.under_way.get_or_insert_default();
        in_the_point.pictures += finished.pictures.len() as u32 + finished.untimed;
        for picture in &finished.pictures {
            let before = self
                .last_picture_finished_at_ns
                .replace(picture.finished_at_ns);
            // Which two an untimed picture came between is not known.
            if let Some(before) = before.filter(|_| !one_is_untimed) {
                in_the_point
                    .gaps
                    .count(picture.finished_at_ns.saturating_sub(before));
            }
        }
        if one_is_untimed {
            self.last_picture_finished_at_ns = None;
        }
    }
}

/// What a wire runs between, the same each time the wire is made again.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct EndsOfAWire {
    source_node: String,
    output: String,
    target_node: String,
    input: String,
}

/// A wire's counts since it was made.
#[derive(Debug, Clone, Copy, Default)]
struct CountsOfAWireSoFar {
    made: u64,
    sent: u64,
    read: u64,
    passed_over: u64,
    dropped: u64,
}

/// What became of a wire's messages so far in the point under way.
#[derive(Debug, Default)]
struct WireInThePointUnderWay {
    sent: u64,
    read: u64,
    passed_over: u64,
    dropped: u64,
    ages_of_the_last_read_ms: Vec<f64>,
    longest_age_ms: Option<f64>,
}

/// What became of a wire's messages in one point.
#[derive(Debug, Clone, Copy)]
struct WireInOnePoint {
    sent: u32,
    read: u32,
    passed_over: u32,
    dropped: u32,
    median_age: FigureKept,
    longest_age: FigureKept,
}

impl WireInThePointUnderWay {
    fn as_the_point(&mut self) -> WireInOnePoint {
        let ages = &mut self.ages_of_the_last_read_ms;
        ages.sort_by(f64::total_cmp);
        WireInOnePoint {
            sent: in_four_bytes(self.sent),
            read: in_four_bytes(self.read),
            passed_over: in_four_bytes(self.passed_over),
            dropped: in_four_bytes(self.dropped),
            median_age: FigureKept::of(ages.get(ages.len() / 2).copied()),
            longest_age: FigureKept::of(self.longest_age_ms),
        }
    }
}

#[derive(Debug)]
struct WireOverThePastHour {
    link: String,
    source: EndOfAMeasuredWireOnTheWire,
    target: EndOfAMeasuredWireOnTheWire,
    points: DidInEachPoint<WireInOnePoint>,
    under_way: Option<Box<WireInThePointUnderWay>>,
    counted_so_far: CountsOfAWireSoFar,
}

impl WireOverThePastHour {
    /// Count what `counts` holds at `place` for `second`, of the wire made as `made`.
    fn count(
        &mut self,
        second: SecondCounted,
        made: u64,
        counts: &WireCountsOfOneSecondOnTheWire,
        place: usize,
    ) {
        let now = CountsOfAWireSoFar {
            made,
            sent: counts.sent[place],
            read: counts.read[place],
            passed_over: counts.passed_over[place],
            dropped: counts.dropped[place],
        };
        let before = std::mem::replace(&mut self.counted_so_far, now);
        let before = if before.made != made {
            CountsOfAWireSoFar::default()
        } else if second.follows_the_last {
            before
        } else {
            now
        };
        let in_the_point = self.under_way.get_or_insert_default();
        in_the_point.sent += counted_since(before.sent, now.sent);
        in_the_point.read += counted_since(before.read, now.read);
        in_the_point.passed_over += counted_since(before.passed_over, now.passed_over);
        in_the_point.dropped += counted_since(before.dropped, now.dropped);
        let age = |ages: &Option<Vec<Option<f64>>>| ages.as_ref().and_then(|ages| ages[place]);
        in_the_point
            .ages_of_the_last_read_ms
            .extend(age(&counts.age_of_the_last_read_ms));
        if let Some(oldest) = age(&counts.age_of_the_oldest_read_ms) {
            in_the_point.longest_age_ms = Some(
                in_the_point
                    .longest_age_ms
                    .map_or(oldest, |longest| longest.max(oldest)),
            );
        }
    }
}

/// What was counted between `before` and `now`: a count lower than before started again at zero.
fn counted_since(before: u64, now: u64) -> u64 {
    now.checked_sub(before).unwrap_or(now)
}

fn in_four_bytes(count: u64) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

impl PastHourOfOneProject {
    /// Count `second`, measured at `measured_at`, with the pictures `recorder` noted since.
    pub(crate) fn count(
        &self,
        measured_at: MomentOfAMeasurement,
        second: &MeasuredOfOneSecond,
        recorder: &PerformanceRecorderOfOneProject,
    ) {
        let second_end_ns = the_end_of_the_second_last_ended_by(measured_at.monotonic_ns);
        let ends_at_ns = second_end_ns.next_multiple_of(NANOSECONDS_OF_A_POINT);
        let mut kept = self.kept.lock();
        if kept
            .under_way
            .is_some_and(|under_way| under_way.ends_at_ns != ends_at_ns)
        {
            kept.end_the_point_under_way();
        }
        let last_ended_at_ns = kept.last_second_ended_at_ns.replace(second_end_ns);
        if last_ended_at_ns == Some(second_end_ns) {
            return;
        }
        let counted = SecondCounted {
            ended_at_ns: second_end_ns,
            follows_the_last: last_ended_at_ns
                .is_none_or(|last| last + NANOSECONDS_IN_A_SECOND == second_end_ns),
        };
        kept.note_a_second(measured_at, ends_at_ns, second);
        kept.count_the_nodes(counted, second, recorder);
        kept.count_the_wires(counted, second);
        if second_end_ns == ends_at_ns {
            kept.end_the_point_under_way();
        }
        kept.let_go_of_what_is_old(measured_at.monotonic_ns);
    }

    /// Let go of all that is more than an hour old at `now_ns` of the machine's monotonic clock.
    pub(crate) fn let_go_of_what_is_old(&self, now_ns: u64) {
        self.kept.lock().let_go_of_what_is_old(now_ns);
    }

    /// The hour before `now_ns` of each of the nodes of the UUIDs `nodes` and of the wires `graph`
    /// gives the ids `links`, but those it does not hold; how long a tick is, it does not tell.
    pub(crate) fn read(
        &self,
        now_ns: u64,
        nodes: &[Uuid],
        links: &[String],
    ) -> ReadPastHourToolResult {
        let mut kept = self.kept.lock();
        kept.let_go_of_what_is_old(now_ns);
        ReadPastHourToolResult {
            tick_ms: None,
            points: PointsOfThePastHourOnTheWire {
                ended_at_us: kept.of_each_point(|point| point.ended_at.monotonic_ns / 1_000),
                ended_at_unix_ms: kept.of_each_point(|point| point.ended_at.unix_ms),
                seconds_measured: kept.of_each_point(|point| point.seconds_measured),
                ticks_skipped_for_the_graphics_card: kept
                    .of_each_point(|point| point.ticks_skipped_for_the_graphics_card),
            },
            nodes: nodes
                .iter()
                .filter_map(|node| Some(kept.hour_of_a_node(*node, kept.nodes.get(node)?)))
                .collect(),
            wires: links
                .iter()
                .flat_map(|link| kept.wires.values().filter(move |wire| wire.link == *link))
                .map(|wire| kept.hour_of_a_wire(wire))
                .collect(),
        }
    }
}

impl KeptOfThePastHour {
    /// Note `second`, measured at `measured_at`, as one of the point that ends at `ends_at_ns`.
    fn note_a_second(
        &mut self,
        measured_at: MomentOfAMeasurement,
        ends_at_ns: u64,
        second: &MeasuredOfOneSecond,
    ) {
        let skipped_so_far = second.ticks_skipped_for_the_graphics_card_so_far;
        let skipped_before = std::mem::replace(
            &mut self.ticks_skipped_for_the_graphics_card_so_far,
            skipped_so_far,
        );
        let under_way = self.under_way.get_or_insert(PointUnderWay {
            ends_at_ns,
            seconds_measured: 0,
            ticks_skipped_for_the_graphics_card: 0,
            last_counted_at: measured_at,
        });
        under_way.seconds_measured += 1;
        under_way.ticks_skipped_for_the_graphics_card +=
            counted_since(skipped_before, skipped_so_far);
        under_way.last_counted_at = measured_at;
    }

    fn count_the_nodes(
        &mut self,
        counted: SecondCounted,
        second: &MeasuredOfOneSecond,
        recorder: &PerformanceRecorderOfOneProject,
    ) {
        let nodes = &second.nodes;
        let mut values_of_each_node: HashMap<&str, Vec<(&str, f64)>> = HashMap::new();
        let reported = &second.steps_and_values;
        for (value, last) in reported
            .listed
            .values
            .iter()
            .zip(&reported.came_to.last_value)
        {
            values_of_each_node
                .entry(&value.node_id)
                .or_default()
                .push((&value.name, *last));
        }
        for ((listed, (node_uuid, runs)), graphics_ms) in nodes
            .listed
            .0
            .iter()
            .zip(&nodes.runs)
            .zip(&nodes.did.graphics_ms)
        {
            let values = values_of_each_node.remove(listed.node_id.as_str());
            if runs.is_none() && graphics_ms.is_none() && values.is_none() {
                continue;
            }
            let node = self.nodes.entry(*node_uuid).or_default();
            node.name.clone_from(&listed.node);
            node.comp.clone_from(&listed.comp);
            for (name, last) in values.into_iter().flatten() {
                match node.values.get_mut(name) {
                    Some(value) => value.under_way = Some(last),
                    None => {
                        let value = ValueOverThePastHour {
                            under_way: Some(last),
                            ..ValueOverThePastHour::default()
                        };
                        node.values.insert(name.to_owned(), value);
                    }
                }
            }
            let in_the_point = node.under_way.get_or_insert_default();
            if let Some(graphics_ms) = graphics_ms {
                *in_the_point.graphics_ms.get_or_insert_default() += graphics_ms;
            }
            let Some(runs) = runs else { continue };
            in_the_point.runs.add_the_runs_of(runs);
            in_the_point.ticks_skipped += runs.ticks_skipped;
            if let Some(processor_time_ns) = runs.processor_time_ns() {
                *in_the_point.processor_time_ns.get_or_insert_default() += processor_time_ns;
            }
            node.count_the_pictures(
                counted,
                recorder.pictures_finished_since(*node_uuid, node.pictures_told_so_far),
            );
        }
    }

    fn count_the_wires(&mut self, counted: SecondCounted, second: &MeasuredOfOneSecond) {
        let wires = &second.wires;
        for (place, wire) in wires.listed.counted.iter().enumerate() {
            let ends = EndsOfAWire {
                source_node: wire.source.node_id.clone(),
                output: wire.source.port.clone(),
                target_node: wire.target.node_id.clone(),
                input: wire.target.port.clone(),
            };
            let kept = self
                .wires
                .entry(ends)
                .or_insert_with(|| WireOverThePastHour {
                    link: String::new(),
                    source: wire.source.clone(),
                    target: wire.target.clone(),
                    points: DidInEachPoint::default(),
                    under_way: None,
                    counted_so_far: CountsOfAWireSoFar::default(),
                });
            kept.link.clone_from(&wire.link);
            kept.source.clone_from(&wire.source);
            kept.target.clone_from(&wire.target);
            kept.count(counted, wire.made, &wires.counts, place);
        }
    }

    fn end_the_point_under_way(&mut self) {
        let Some(ended) = self.under_way.take() else {
            return;
        };
        let point = self.points_let_go_of + self.points.len() as u32;
        for node in self.nodes.values_mut() {
            if let Some(did) = node.under_way.take() {
                node.points
                    .0
                    .push_back((point, did.as_the_point(ended.seconds_measured)));
            }
            for value in node.values.values_mut() {
                if let Some(last) = value.under_way.take() {
                    value
                        .points
                        .0
                        .push_back((point, FigureKept::of(Some(last))));
                }
            }
        }
        for wire in self.wires.values_mut() {
            if let Some(mut counted) = wire.under_way.take() {
                wire.points.0.push_back((point, counted.as_the_point()));
            }
        }
        let PointUnderWay {
            ends_at_ns,
            last_counted_at,
            ..
        } = ended;
        let unix_ms = last_counted_at.unix_ms as i64
            + (ends_at_ns as i64 - last_counted_at.monotonic_ns as i64) / 1_000_000;
        self.points.push_back(PointOfThePastHour {
            ended_at: MomentOfAMeasurement {
                monotonic_ns: ends_at_ns,
                unix_ms: unix_ms as u64,
            },
            seconds_measured: ended.seconds_measured,
            ticks_skipped_for_the_graphics_card: ended.ticks_skipped_for_the_graphics_card,
        });
    }

    fn let_go_of_what_is_old(&mut self, now_ns: u64) {
        let Some(newest_let_go_of_ns) = now_ns.checked_sub(KEPT_FOR_NS) else {
            return;
        };
        if self
            .under_way
            .is_some_and(|under_way| under_way.ends_at_ns <= newest_let_go_of_ns)
        {
            self.end_the_point_under_way();
        }
        let let_go_of_before = self.points_let_go_of;
        while self
            .points
            .front()
            .is_some_and(|point| point.ended_at.monotonic_ns <= newest_let_go_of_ns)
        {
            self.points.pop_front();
            self.points_let_go_of += 1;
        }
        let first = self.points_let_go_of;
        if first == let_go_of_before {
            return;
        }
        self.nodes.retain(|_, node| {
            node.values
                .retain(|_, value| value.points.keeps_any_from(first) || value.under_way.is_some());
            node.points.keeps_any_from(first) || node.under_way.is_some()
        });
        self.wires
            .retain(|_, wire| wire.points.keeps_any_from(first) || wire.under_way.is_some());
    }

    fn of_each_point<Fact>(&self, fact: impl Fn(&PointOfThePastHour) -> Fact) -> Vec<Fact> {
        self.points.iter().map(fact).collect()
    }

    fn hour_of_a_node(
        &self,
        node_uuid: Uuid,
        node: &NodeOverThePastHour,
    ) -> NodeOverThePastHourOnTheWire {
        let did = node
            .points
            .in_the_points(self.points_let_go_of, self.points.len());
        NodeOverThePastHourOnTheWire {
            node_id: node_uuid.to_string(),
            node: node.name.clone(),
            comp: node.comp.clone(),
            runs: did.counts(|did| did.runs),
            median_ms: did.figures(|did| did.median),
            ninety_ninth_percentile_ms: did.figures(|did| did.ninety_ninth_percentile),
            longest_ms: did.figures(|did| did.longest),
            processor_ms_a_second: did.figures(|did| did.processor_a_second),
            graphics_ms_a_second: did.figures(|did| did.graphics_a_second),
            ticks_skipped: did.counts(|did| did.ticks_skipped),
            pictures: did.counts(|did| did.pictures),
            median_gap_ms: did.figures(|did| did.median_gap),
            ninety_ninth_percentile_gap_ms: did.figures(|did| did.ninety_ninth_percentile_gap),
            longest_gap_ms: did.figures(|did| did.longest_gap),
            values: node
                .values
                .iter()
                .map(|(name, value)| ValueOverThePastHourOnTheWire {
                    name: name.clone(),
                    last_value: value
                        .points
                        .in_the_points(self.points_let_go_of, self.points.len())
                        .0
                        .into_iter()
                        .map(|last| last.and_then(|last| last.told_whole()))
                        .collect(),
                })
                .collect(),
        }
    }

    fn hour_of_a_wire(&self, wire: &WireOverThePastHour) -> WireOverThePastHourOnTheWire {
        let did = wire
            .points
            .in_the_points(self.points_let_go_of, self.points.len());
        WireOverThePastHourOnTheWire {
            link: wire.link.clone(),
            source: wire.source.clone(),
            target: wire.target.clone(),
            sent: did.counts(|did| did.sent),
            read: did.counts(|did| did.read),
            passed_over: did.counts(|did| did.passed_over),
            dropped: did.counts(|did| did.dropped),
            median_age_ms: did.figures(|did| did.median_age),
            longest_age_ms: did.figures(|did| did.longest_age),
        }
    }
}

#[cfg(test)]
mod tests;
