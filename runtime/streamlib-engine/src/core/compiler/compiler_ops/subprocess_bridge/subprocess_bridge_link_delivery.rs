// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Handing a running subprocess what is wired after its setup command.

use std::sync::Arc;

use crate::core::error::{Error, PortDirection, Result};
use crate::core::nodes::{
    ContentsEditAnswer, OutOfProcessFarSideLinkDelivery, OutOfProcessLinkWireReply,
    PlaceOnTheBeatToldToAFarSide,
};

use super::{
    OUT_OF_PROCESS_COMMAND_ID_FIELD, ParentSideOfOneSubprocessBridgeSharedByItsThreads,
    refusal_of_a_link_into_a_helper_process_that_failed,
};

/// How links wired after a subprocess's setup command reach it: `wire_link`
/// and `unwire_link` frames written straight onto its bridge's socket.
pub struct SubprocessBridgeLinkDelivery {
    pub(super) node_display_name: String,
    pub(super) parent_side: Arc<ParentSideOfOneSubprocessBridgeSharedByItsThreads>,
}

impl OutOfProcessFarSideLinkDelivery for SubprocessBridgeLinkDelivery {
    /// The answer arrives on its own rpc tag, carrying the command's id, which
    /// the reader routes to `answer_cell`. The send never waits on that answer:
    /// the compiler hands links over holding the graph's write lock. A link end
    /// handed over again cancels the attempt before it.
    fn hand_over_a_link_wired_after_setup(
        &self,
        port_direction: PortDirection,
        link_wiring: &serde_json::Value,
        answer_cell: Arc<OutOfProcessLinkWireReply>,
    ) -> Result<()> {
        if self.parent_side.the_subprocess_was_given_up_on() {
            return Err(Error::Runtime(
                refusal_of_a_link_into_a_helper_process_that_failed(
                    &self.node_display_name,
                    &self.parent_side.node_run_id,
                ),
            ));
        }
        let Some(link_id) = link_wiring.get("link_id").and_then(|id| id.as_str()) else {
            return Err(Error::Configuration(format!(
                "the wiring handed to node '{}' ({}) names no link, so its helper \
                 process could not answer for one",
                self.node_display_name, self.parent_side.node_run_id
            )));
        };
        let command_id = self.parent_side.mint_an_out_of_process_command_id();
        // Registered before the send: the subprocess can answer the moment the
        // frame lands.
        self.parent_side
            .links_awaiting_their_wire_reply
            .await_the_answer_to_a_link_wire_attempt(
                command_id,
                link_id.to_string(),
                port_direction,
                answer_cell,
            );
        self.parent_side
            .write_frame_or_give_up_on_the_subprocess(&serde_json::json!({
                "cmd": "wire_link",
                OUT_OF_PROCESS_COMMAND_ID_FIELD: command_id,
                "direction": port_direction.as_wire_str(),
                "link": link_wiring,
            }))
    }

    /// Unanswered, like `run`. Cancels every attempt still waiting to wire
    /// the link.
    fn tell_the_far_side_a_link_was_unwired(
        &self,
        port_direction: PortDirection,
        local_port_name: &str,
        link_id: &str,
    ) -> Result<()> {
        // A link on its way out is owed no answer; left waiting, a subprocess
        // that dies later would refuse a link the graph no longer has.
        self.parent_side
            .links_awaiting_their_wire_reply
            .cancel_every_attempt_to_wire_link(link_id);
        if self.parent_side.the_subprocess_was_given_up_on() {
            return Ok(());
        }
        self.parent_side
            .write_frame_or_give_up_on_the_subprocess(&serde_json::json!({
                "cmd": "unwire_link",
                "direction": port_direction.as_wire_str(),
                "port": local_port_name,
                "link_id": link_id,
            }))
    }

    /// Answered like `wire_link`, for the island's link and the input end it
    /// feeds: the reader imports and compiles the island's nodes before it says
    /// it evaluates them.
    fn hand_over_a_function_node_island_wired_after_setup(
        &self,
        function_node_island: &serde_json::Value,
        answer_cell: Arc<OutOfProcessLinkWireReply>,
    ) -> Result<()> {
        if self.parent_side.the_subprocess_was_given_up_on() {
            return Err(Error::Runtime(
                refusal_of_a_link_into_a_helper_process_that_failed(
                    &self.node_display_name,
                    &self.parent_side.node_run_id,
                ),
            ));
        }
        let Some(link_id) = function_node_island
            .get("link_id")
            .and_then(|id| id.as_str())
        else {
            return Err(Error::Configuration(format!(
                "the function node island handed to node '{}' ({}) names no link, so its \
                 helper process could not answer for it",
                self.node_display_name, self.parent_side.node_run_id
            )));
        };
        let command_id = self.parent_side.mint_an_out_of_process_command_id();
        self.parent_side
            .links_awaiting_their_wire_reply
            .await_the_answer_to_a_link_wire_attempt(
                command_id,
                link_id.to_string(),
                PortDirection::Input,
                answer_cell,
            );
        self.parent_side
            .write_frame_or_give_up_on_the_subprocess(&serde_json::json!({
                "cmd": "feed_island",
                OUT_OF_PROCESS_COMMAND_ID_FIELD: command_id,
                "island": function_node_island,
            }))
    }

    /// Unanswered, like `unwire_link`.
    fn tell_the_far_side_a_function_node_island_was_unwired(
        &self,
        input_port: &str,
        link_id: &str,
    ) -> Result<()> {
        self.parent_side
            .links_awaiting_their_wire_reply
            .cancel_every_attempt_to_wire_link(link_id);
        if self.parent_side.the_subprocess_was_given_up_on() {
            return Ok(());
        }
        self.parent_side
            .write_frame_or_give_up_on_the_subprocess(&serde_json::json!({
                "cmd": "unfeed_island",
                "port": input_port,
                "link_id": link_id,
            }))
    }

    /// Unanswered, like `unwire_link`.
    fn hand_over_the_unlinked_input_values(
        &self,
        input_values: &serde_json::Map<String, serde_json::Value>,
        fired: &[String],
    ) -> Result<()> {
        if self.parent_side.the_subprocess_was_given_up_on() {
            return Ok(());
        }
        let mut command = serde_json::json!({
            "cmd": "set_input_values",
            "input_values": input_values,
        });
        if !fired.is_empty() {
            command["fired"] = serde_json::json!(fired);
        }
        self.parent_side
            .write_frame_or_give_up_on_the_subprocess(&command)
    }

    /// Unanswered, like `set_input_values`: a depth that arrives late only
    /// orders one step's runs, since the helper notes the depth it waits at,
    /// and beat inbound links its setup command didn't carry leave the node
    /// running on arrival until they come. The same beat inbound links are sent once, and
    /// count as told only once written to the subprocess.
    fn tell_the_far_side_its_place_on_the_beat(
        &self,
        told: &PlaceOnTheBeatToldToAFarSide,
    ) -> Result<()> {
        if self.parent_side.the_subprocess_was_given_up_on() {
            return Ok(());
        }
        match told {
            PlaceOnTheBeatToldToAFarSide::ItsDepthInEachStep(depth) => self
                .parent_side
                .write_frame_or_give_up_on_the_subprocess(&serde_json::json!({
                    "cmd": "set_depth_in_each_step",
                    "depth": depth,
                })),
            PlaceOnTheBeatToldToAFarSide::ItsBeatInboundLinks(beat_inbound_link_ids) => {
                let mut told_before = self.parent_side.beat_inbound_link_ids_told.lock();
                if told_before.as_ref() == Some(beat_inbound_link_ids) {
                    return Ok(());
                }
                self.parent_side
                    .write_frame_or_give_up_on_the_subprocess(&serde_json::json!({
                        "cmd": "set_beat_inbound_links",
                        "link_ids": beat_inbound_link_ids.as_ref(),
                    }))?;
                *told_before = Some(Arc::clone(beat_inbound_link_ids));
                Ok(())
            }
        }
    }

    fn note_the_beat_inbound_links_its_setup_command_carried(
        &self,
        beat_inbound_link_ids: Arc<[String]>,
    ) {
        *self.parent_side.beat_inbound_link_ids_told.lock() = Some(beat_inbound_link_ids);
    }

    /// `None` as well once the subprocess was given up on.
    fn beat_inbound_link_ids_it_was_told(&self) -> Option<Arc<[String]>> {
        if self.parent_side.the_subprocess_was_given_up_on() {
            return None;
        }
        self.parent_side.beat_inbound_link_ids_told.lock().clone()
    }

    /// Answered on its own rpc tag, like `wire_link`, and taken by the helper on its main
    /// thread between two runs of its node, so the edit never races one.
    fn ask_the_far_sides_node_to_edit_its_contents(
        &self,
        edit: &serde_json::Map<String, serde_json::Value>,
        answer: std::sync::mpsc::SyncSender<ContentsEditAnswer>,
    ) -> Result<()> {
        if self.parent_side.the_subprocess_was_given_up_on() {
            return Err(Error::Runtime(format!(
                "node '{}' ({}) has failed, so it edits no contents",
                self.node_display_name, self.parent_side.node_run_id
            )));
        }
        let command_id = self.parent_side.mint_an_out_of_process_command_id();
        // Registered before the send: the subprocess can answer the moment the frame lands.
        self.parent_side
            .contents_edits_awaiting_their_answer
            .await_the_answer_to(command_id, answer);
        let sent = self
            .parent_side
            .write_frame_or_give_up_on_the_subprocess(&serde_json::json!({
                "cmd": "edit_contents",
                OUT_OF_PROCESS_COMMAND_ID_FIELD: command_id,
                "edit": edit,
            }));
        if sent.is_err() {
            self.parent_side
                .contents_edits_awaiting_their_answer
                .forget(command_id);
        }
        sent
    }

    fn refuse_every_link_still_awaiting_the_far_sides_answer(&self, reason: &str) {
        self.parent_side
            .links_awaiting_their_wire_reply
            .refuse_every_link_still_awaiting_an_answer(reason);
    }
}
