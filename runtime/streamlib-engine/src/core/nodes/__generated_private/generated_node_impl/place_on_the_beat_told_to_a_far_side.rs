// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use super::{NotHandedToTheFarSide, OutOfProcessLinkWiringEnvelope};

/// What a far side is told of its node's place on its project's beat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaceOnTheBeatToldToAFarSide {
    /// The depth its node waits at in each step among its project's nodes that run in each
    /// step: the continuous nodes and the reactive nodes following them.
    ItsDepthInEachStep(u32),
    /// The inbound links of its reactive node from nodes on the project's beat, which the node
    /// follows: once for each tick they bring while its project runs free of the step barrier,
    /// and once each step, in its wave, behind it; empty when none is, so it runs whenever an
    /// input arrives.
    ItsBeatInboundLinks(Arc<[String]>),
}

impl OutOfProcessLinkWiringEnvelope {
    /// Tell the far side the inbound links of its reactive node from nodes on the beat of a
    /// project running free of the step barrier. A far side not sent its setup command yet, or
    /// started in place of one that died, takes them with that command.
    pub(crate) fn tell_the_far_side_its_beat_inbound_links_on_a_free_clock(
        &self,
        beat_inbound_link_ids: Arc<[String]>,
    ) -> std::result::Result<(), NotHandedToTheFarSide> {
        let mut recorded = self
            .recorded_links_and_how_the_next_reaches_the_far_side
            .lock();
        recorded.beat_inbound_link_ids_told_on_a_free_clock =
            Some(Arc::clone(&beat_inbound_link_ids));
        match recorded.delivery_past_its_setup_command() {
            Ok(delivery) => delivery
                .tell_the_far_side_its_place_on_the_beat(
                    &PlaceOnTheBeatToldToAFarSide::ItsBeatInboundLinks(beat_inbound_link_ids),
                )
                .map_err(NotHandedToTheFarSide::Refused),
            Err(NotHandedToTheFarSide::NotSetUpYet) => Ok(()),
            Err(refused) => Err(refused),
        }
    }

    /// Tell a far side past its setup command its node's place in each step of a project
    /// running behind the step barrier. Refused, as its node not running yet, while the far
    /// side has not been sent its setup command, which carries none of it: a node follows the
    /// steps from the first one opened to it.
    pub(crate) fn tell_a_far_side_past_its_setup_command_its_place_in_each_step(
        &self,
        told: &PlaceOnTheBeatToldToAFarSide,
    ) -> std::result::Result<(), NotHandedToTheFarSide> {
        let mut recorded = self
            .recorded_links_and_how_the_next_reaches_the_far_side
            .lock();
        recorded.beat_inbound_link_ids_told_on_a_free_clock = None;
        recorded
            .delivery_past_its_setup_command()?
            .tell_the_far_side_its_place_on_the_beat(told)
            .map_err(NotHandedToTheFarSide::Refused)
    }

    /// The beat inbound links its far side past its setup command was last told and took, by that
    /// command or since; `None` before the setup command goes out, once the far side is gone,
    /// and for a far side whose setup command carried none until it is told them.
    pub(crate) fn beat_inbound_link_ids_its_far_side_was_told(&self) -> Option<Arc<[String]>> {
        self.recorded_links_and_how_the_next_reaches_the_far_side
            .lock()
            .delivery_past_its_setup_command()
            .ok()?
            .beat_inbound_link_ids_it_was_told()
    }
}
