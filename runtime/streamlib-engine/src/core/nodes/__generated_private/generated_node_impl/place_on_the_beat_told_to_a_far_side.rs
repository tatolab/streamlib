// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

/// What a far side past its setup command is told of its node's place on its project's beat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaceOnTheBeatToldToAFarSide {
    /// The depth among its project's continuous nodes its node waits at in each step.
    ItsDepthInEachStep(u32),
    /// The inbound links of its reactive node from nodes on the project's beat, which the node
    /// waits on for each tick while its project runs free of the step barrier; empty when none
    /// is, so it runs whenever an input arrives.
    ItsBeatInboundLinks(Arc<[String]>),
}
