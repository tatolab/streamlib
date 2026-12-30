// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The moments of a recording: lines logged, on their node's rows where one is known, and the
//! project's edits and markers.

use std::ops::Range;

use super::super::moments_of_a_recording::{
    AuthorOfAMoment, MomentOfARecording, WhatHappenedAtAMoment,
};
use super::*;

/// A track of one kind of moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum TrackOfMoments {
    /// The one those of no node are under, itself under the project's.
    OfTheProject,
    LinesOfANode(RowOfANodeInRecordings),
    LinesOfNoNode,
    Edits,
    Markers,
    EventsLost,
}

impl TrackOfMoments {
    fn name(self) -> &'static str {
        match self {
            Self::OfTheProject => TRACK_NAME_OF_MOMENTS_OF_THE_PROJECT,
            Self::LinesOfANode(_) | Self::LinesOfNoNode => TRACK_NAME_OF_LOG_LINES,
            Self::Edits => TRACK_NAME_OF_EDITS,
            Self::Markers => TRACK_NAME_OF_MARKERS,
            Self::EventsLost => TRACK_NAME_OF_EVENTS_LOST,
        }
    }
}

impl PerfettoTraceEncoder {
    /// Append `moment` to `file_bytes`, a point on the track of its kind.
    pub(super) fn append_a_moment(
        &mut self,
        moment: &MomentOfARecording,
        node_of_the_row: impl FnOnce(RowOfANodeInRecordings) -> Option<NodeOfARow>,
        file_bytes: &mut Vec<u8>,
    ) {
        let (its_track, facts) = match &moment.what_happened {
            WhatHappenedAtAMoment::LineLogged { row, level, target } => (
                row.map_or(TrackOfMoments::LinesOfNoNode, TrackOfMoments::LinesOfANode),
                [
                    (FactName::Level, FactValue::Text(level.as_str())),
                    (FactName::Target, FactValue::TextSaidOnce(target)),
                ],
            ),
            WhatHappenedAtAMoment::Edit(author) => {
                (TrackOfMoments::Edits, facts_of_the_author(author))
            }
            WhatHappenedAtAMoment::Marker(author) => {
                (TrackOfMoments::Markers, facts_of_the_author(author))
            }
        };
        let parent_track = if let TrackOfMoments::LinesOfANode(row) = its_track {
            track_of_the_node_written(
                &mut self.node_of_each_track_written,
                row,
                node_of_the_row,
                file_bytes,
            );
            track_of_the_node(row)
        } else {
            self.track_of_moments_of_the_project(file_bytes)
        };
        let track = self.track_of_moments(its_track, parent_track, file_bytes);
        self.names.append_an_event(
            file_bytes,
            EventOfARecording {
                event_type: INSTANT,
                track,
                name: NameOfAnEvent::SaidOnce(&moment.words),
                at_ns: moment.at_ns.saturating_sub(self.began_at_monotonic_ns),
                facts: &facts,
                arrows: ArrowsOfAnEvent::default(),
            },
        );
    }

    /// Append to `file_bytes` that `events` were lost at some moment of `during`, counted since the
    /// recording began.
    pub(in super::super) fn append_events_lost(
        &mut self,
        events: u64,
        during: Range<u64>,
        file_bytes: &mut Vec<u8>,
    ) {
        let parent_track = self.track_of_moments_of_the_project(file_bytes);
        let track = self.track_of_moments(TrackOfMoments::EventsLost, parent_track, file_bytes);
        self.names.append_a_slice(
            file_bytes,
            SliceOfARecording {
                track,
                name: TRACK_NAME_OF_EVENTS_LOST,
                begins_at_ns: during.start,
                lasts_ns: during.end.saturating_sub(during.start),
                facts: &[(FactName::EventsLost, FactValue::Unsigned(events))],
            },
        );
    }

    fn track_of_moments_of_the_project(&mut self, file_bytes: &mut Vec<u8>) -> u64 {
        self.track_of_moments(
            TrackOfMoments::OfTheProject,
            TRACK_OF_THE_PROJECT,
            file_bytes,
        )
    }

    fn track_of_moments(
        &mut self,
        its_track: TrackOfMoments,
        parent_track: u64,
        file_bytes: &mut Vec<u8>,
    ) -> u64 {
        track_written(
            &mut self.tracks_of_moments_written,
            FIRST_TRACK_OF_MOMENTS,
            its_track,
            |its_track, track| {
                append_a_track(file_bytes, track, its_track.name(), Some(parent_track));
            },
        )
    }
}

fn facts_of_the_author(author: &AuthorOfAMoment) -> [(FactName, FactValue<'_>); 2] {
    [
        (FactName::Author, FactValue::TextSaidOnce(&author.name)),
        (FactName::AuthorKind, FactValue::Text(author.kind.as_str())),
    ]
}
