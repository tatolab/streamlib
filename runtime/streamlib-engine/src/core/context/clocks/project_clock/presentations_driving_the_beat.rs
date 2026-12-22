// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A project clock whose beat the pictures a presenter shows may drive: each presentation it is
//! reported is a frame of the beat's source, written the moment it is reported, so the ticks run
//! at the display's own rate and in phase with it.

use std::collections::VecDeque;

use streamlib_runtime_client_contract::local_api_wire_contract::{
    BeatAsAPresenterFindsIt, ProjectBeatSource,
};

use super::super::project_beat_driven_by_its_source::FramesOfABeatSource;
use super::{ProjectClock, machine_monotonic_now_ns};

/// How many of a presenter's latest reports say where its clock stands against the machine's:
/// about a second of them, over which two clocks do not drift apart enough to matter.
const REPORTS_A_PRESENTERS_CLOCK_IS_READ_FROM: usize = 128;

/// One picture a presenter showed, as it reports it, both times on the presenter's own clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PresentationReported {
    /// Its place in the presenter's sequence, counting the presentations it missed.
    pub sequence: u64,
    /// When the picture was shown, in nanoseconds.
    pub presented_at_ns: i64,
    /// When the report was sent, in nanoseconds.
    pub sent_at_ns: i64,
}

/// The presenter whose pictures drive a beat, and where its clock stands against the machine's.
#[derive(Debug)]
pub(super) struct PresenterDrivingTheBeat {
    presenter: String,
    newest_sequence: u64,
    /// For each of its latest reports, when it was received on the machine's clock less when it
    /// was sent on the presenter's: how far the machine's runs ahead, and the time the report
    /// took to arrive.
    received_less_sent_ns: VecDeque<i64>,
}

impl PresenterDrivingTheBeat {
    fn named(presenter: &str) -> Self {
        Self {
            presenter: presenter.to_owned(),
            newest_sequence: 0,
            received_less_sent_ns: VecDeque::with_capacity(REPORTS_A_PRESENTERS_CLOCK_IS_READ_FROM),
        }
    }

    /// The machine time `presentation`, received at machine time `received_machine_ns`, was
    /// shown at. The report that arrived soonest after it was sent says where the presenter's
    /// clock stands, so one that arrives late moves no tick.
    fn machine_ns_of(
        &mut self,
        presentation: PresentationReported,
        received_machine_ns: i64,
    ) -> i64 {
        if self.received_less_sent_ns.len() == REPORTS_A_PRESENTERS_CLOCK_IS_READ_FROM {
            self.received_less_sent_ns.pop_front();
        }
        let this_ones = received_machine_ns.saturating_sub(presentation.sent_at_ns);
        self.received_less_sent_ns.push_back(this_ones);
        let machine_less_presenter_ns = self
            .received_less_sent_ns
            .iter()
            .copied()
            .min()
            .unwrap_or(this_ones);
        presentation
            .presented_at_ns
            .saturating_add(machine_less_presenter_ns)
    }
}

impl ProjectClock {
    /// Take `presentation`, a picture `presenter` showed, as one tick of the beat when this
    /// clock names a presenter as its beat's source: counted from the presentation that took the
    /// beat, its time the time the picture was shown. While one presenter's pictures drive the
    /// beat, another's change nothing, and nor does one of its own no later than its last.
    pub fn take_a_presentation_reported(
        &self,
        presenter: &str,
        presentation: PresentationReported,
    ) -> BeatAsAPresenterFindsIt {
        self.take_a_presentation_reported_when(
            presenter,
            presentation,
            machine_monotonic_now_ns(),
            machine_monotonic_now_ns,
        )
    }

    /// [`Self::take_a_presentation_reported`], received at machine monotonic
    /// `received_machine_ns`, its tick decided at machine monotonic `machine_now_ns`, read with
    /// the clock held.
    pub(super) fn take_a_presentation_reported_when(
        &self,
        presenter: &str,
        presentation: PresentationReported,
        received_machine_ns: i64,
        machine_now_ns: impl FnOnce() -> i64,
    ) -> BeatAsAPresenterFindsIt {
        let names_a_presenter =
            self.spec.read().beat_source() == Some(&ProjectBeatSource::Presenter);
        if !names_a_presenter {
            return BeatAsAPresenterFindsIt::NotDrivenByPresenters;
        }
        let mut newest_written = self.device_frames_driving_the_beat.newest_written.lock();
        let mut driving = self.device_frames_driving_the_beat.presenter.lock();
        if let Some(driving) = driving
            .as_ref()
            .filter(|_| self.beat_as_it_is_driven().is_driven_by_device_frames())
        {
            if driving.presenter != presenter {
                return BeatAsAPresenterFindsIt::DrivenByAnotherPresenter;
            }
            if presentation.sequence <= driving.newest_sequence {
                return BeatAsAPresenterFindsIt::DrivenByThisPresenter;
            }
        } else {
            tracing::info!(
                presenter,
                "the pictures `{presenter}` shows drive the project's beat, in place of its timer"
            );
            *driving = None;
        }
        let driving = driving.get_or_insert_with(|| PresenterDrivingTheBeat::named(presenter));
        driving.newest_sequence = presentation.sequence;
        let (_, report) = self.decide_the_tick_of_a_device_frame(
            &mut newest_written,
            FramesOfABeatSource::ShownByAPresenter,
            presenter,
            presentation.sequence,
            driving.machine_ns_of(presentation, received_machine_ns),
            machine_now_ns,
        );
        self.report_a_device_frame(report);
        BeatAsAPresenterFindsIt::DrivenByThisPresenter
    }
}
