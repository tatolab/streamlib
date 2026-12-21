// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use super::OutOfProcessLinkWiringEnvelope;

/// What a far side past its setup command is told of its node's place on its project's beat.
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
    /// The beat inbound links its far side past its setup command was last told and took;
    /// `None` before the setup command goes out, once the far side is gone, and for a far side
    /// standing in for one that died until it is told them.
    pub(crate) fn beat_inbound_link_ids_its_far_side_was_told(&self) -> Option<Arc<[String]>> {
        self.recorded_links_and_how_the_next_reaches_the_far_side
            .lock()
            .delivery_past_its_setup_command()
            .ok()?
            .beat_inbound_link_ids_it_was_told()
    }
}
