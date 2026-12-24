// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The work a node reports doing in the background while it runs, such as downloading a file or
//! converting one: what `graph` shows on the node, and the reports kept until it does.

use serde::{Deserialize, Serialize};

/// How many pieces of background work one node shows at once.
pub const PIECES_OF_BACKGROUND_WORK_ONE_NODE_SHOWS: usize = 32;

/// How many bytes of UTF-8 the name of a piece of background work holds.
pub const BYTES_A_BACKGROUND_WORK_NAME_HOLDS: usize = 200;

/// One piece of work a node does in the background, as the node last reported it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct NodeBackgroundWorkOnTheWire {
    /// What the work is, in the node's own words, such as `Downloading room.usdz`; no two pieces
    /// of one node share a name.
    pub name: String,
    /// Whether the work is under way, done or failed.
    pub state: NodeBackgroundWorkStateOnTheWire,
    /// How much of work under way is done, from 0 to 1; absent where the node can't tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub share_done: Option<f64>,
    /// Why the work failed, in the node's own words; absent on work that did not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed_because: Option<String>,
}

/// Whether a piece of a node's background work is under way, done or failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum NodeBackgroundWorkStateOnTheWire {
    /// The node is doing it.
    UnderWay,
    /// The node finished it.
    Done,
    /// The node gave it up.
    Failed,
}

/// Why a report of background work is refused, in words its caller reads.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BackgroundWorkReportRefused {
    #[error(
        "background work is named in 1 to {BYTES_A_BACKGROUND_WORK_NAME_HOLDS} bytes of UTF-8; \
         this name has {0}"
    )]
    NameEmptyOrTooLong(usize),
    #[error("the share of background work done is a number from 0 to 1, not {0}")]
    ShareOutOfRange(String),
    #[error("failed background work takes the reason it failed; it was empty")]
    ReasonEmpty,
    #[error(
        "a node reports at most {PIECES_OF_BACKGROUND_WORK_ONE_NODE_SHOWS} pieces of background \
         work under way at once; {0:?} is one more"
    )]
    TooManyUnderWay(String),
}

/// The background work one node reported, in the order each piece last began.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BackgroundWorkOfOneNode {
    pieces: Vec<NodeBackgroundWorkOnTheWire>,
}

impl BackgroundWorkOfOneNode {
    /// Report the work `name` names under way, `share_done` of it done where the node can tell.
    /// Work that had ended begins again.
    pub fn report_under_way(
        &mut self,
        name: &str,
        share_done: Option<f64>,
    ) -> Result<(), BackgroundWorkReportRefused> {
        if let Some(share) = share_done
            && !(0.0..=1.0).contains(&share)
        {
            return Err(BackgroundWorkReportRefused::ShareOutOfRange(
                share.to_string(),
            ));
        }
        self.report(NodeBackgroundWorkOnTheWire {
            name: name.to_owned(),
            state: NodeBackgroundWorkStateOnTheWire::UnderWay,
            share_done,
            failed_because: None,
        })
    }

    /// Report the work `name` names done.
    pub fn report_done(&mut self, name: &str) -> Result<(), BackgroundWorkReportRefused> {
        self.report(NodeBackgroundWorkOnTheWire {
            name: name.to_owned(),
            state: NodeBackgroundWorkStateOnTheWire::Done,
            share_done: None,
            failed_because: None,
        })
    }

    /// Report the work `name` names failed, for `reason`.
    pub fn report_failed(
        &mut self,
        name: &str,
        reason: &str,
    ) -> Result<(), BackgroundWorkReportRefused> {
        if reason.is_empty() {
            return Err(BackgroundWorkReportRefused::ReasonEmpty);
        }
        self.report(NodeBackgroundWorkOnTheWire {
            name: name.to_owned(),
            state: NodeBackgroundWorkStateOnTheWire::Failed,
            share_done: None,
            failed_because: Some(reason.to_owned()),
        })
    }

    /// The work a node's helper process told as `pieces`, each reported in turn and refused as a
    /// report from the node's own process is.
    pub fn told_by_a_helper(
        pieces: Vec<NodeBackgroundWorkOnTheWire>,
    ) -> Result<Self, BackgroundWorkReportRefused> {
        use NodeBackgroundWorkStateOnTheWire::{Done, Failed, UnderWay};
        let mut told = Self::default();
        for piece in pieces {
            match piece.state {
                UnderWay => told.report_under_way(&piece.name, piece.share_done)?,
                Done => told.report_done(&piece.name)?,
                Failed => told.report_failed(
                    &piece.name,
                    piece.failed_because.as_deref().unwrap_or_default(),
                )?,
            }
        }
        Ok(told)
    }

    /// Forget the work still under way, whose node is no longer there to end it.
    pub fn forget_the_work_under_way(&mut self) {
        self.pieces
            .retain(|piece| piece.state != NodeBackgroundWorkStateOnTheWire::UnderWay);
    }

    /// Each piece, in the order it last began.
    pub fn pieces(&self) -> &[NodeBackgroundWorkOnTheWire] {
        &self.pieces
    }

    fn report(
        &mut self,
        reported: NodeBackgroundWorkOnTheWire,
    ) -> Result<(), BackgroundWorkReportRefused> {
        use NodeBackgroundWorkStateOnTheWire::UnderWay;
        let name_bytes = reported.name.len();
        if name_bytes == 0 || name_bytes > BYTES_A_BACKGROUND_WORK_NAME_HOLDS {
            return Err(BackgroundWorkReportRefused::NameEmptyOrTooLong(name_bytes));
        }
        if let Some(at) = self
            .pieces
            .iter()
            .position(|piece| piece.name == reported.name)
        {
            let begins_again = reported.state == UnderWay && self.pieces[at].state != UnderWay;
            if !begins_again {
                self.pieces[at] = reported;
                return Ok(());
            }
            self.pieces.remove(at);
        }
        if self.pieces.len() == PIECES_OF_BACKGROUND_WORK_ONE_NODE_SHOWS {
            let oldest_ended = self
                .pieces
                .iter()
                .position(|piece| piece.state != UnderWay)
                .ok_or_else(|| {
                    BackgroundWorkReportRefused::TooManyUnderWay(reported.name.clone())
                })?;
            self.pieces.remove(oldest_ended);
        }
        self.pieces.push(reported);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
