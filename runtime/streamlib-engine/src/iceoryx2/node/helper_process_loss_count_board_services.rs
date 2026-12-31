// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The loss-count board of a helper: created by its parent, opened by the helper to write on.

use streamlib_ipc_types::{
    HelperProcessFinishedNodeRunsPageBoardEntry, HelperProcessFunctionNodeCallBreadcrumbBoardEntry,
    HelperProcessFunctionNodeOverrunBoardEntry, HelperProcessFunctionNodeStateBoardEntry,
    HelperProcessLossCountBoardKey, HelperProcessMessagesPageBoardEntry,
    HelperProcessNodeTimingsBoardEntry, HelperProcessStepProgressBoardEntry,
    InboundLinkLossCountBoardSlot, OutputPortBagCountBoardEntry, ReadersOfAnOutputPortBoardEntry,
    RunsOfANodeBySecondBoardEntry,
};

use super::{
    Iceoryx2Node, LOSS_COUNT_BOARD_MAX_NODES, LOSS_COUNT_BOARD_MAX_READERS,
    iceoryx2_service_name_of,
};
use crate::core::error::{Error, Result};
use crate::iceoryx2::helper_process_loss_count_board::{
    HelperProcessLossCountBoard, HelperProcessLossCountBoardWriter, PageAHelperFillsInTurn,
    add_the_entries_of_blocks_and_values, inbound_link_slot_keys, output_port_keys,
    readers_of_an_output_port_keys,
};

impl Iceoryx2Node {
    /// Create the loss-count board a helper spawn writes on: every inbound-link
    /// slot, an entry per declared output port, the step-progress entry, the
    /// call breadcrumb, the overrun entry, a state entry per stateful function
    /// node the helper calls and the pages of its node's finished runs, all zero.
    pub fn create_helper_process_loss_count_board(
        &self,
        service_name: &str,
        output_port_names: Vec<String>,
        stateful_function_node_breadcrumb_numbers: Vec<u32>,
    ) -> Result<HelperProcessLossCountBoard> {
        let service = {
            let node = self.opening_services()?;
            let iceoryx2_service_name = iceoryx2_service_name_of(service_name)?;
            let mut creator = node
                .service_builder(&iceoryx2_service_name)
                .blackboard_creator::<HelperProcessLossCountBoardKey>()
                .max_readers(LOSS_COUNT_BOARD_MAX_READERS)
                .max_nodes(LOSS_COUNT_BOARD_MAX_NODES);
            for key in inbound_link_slot_keys() {
                creator = creator.add_with_default::<InboundLinkLossCountBoardSlot>(key);
            }
            for key in output_port_keys(output_port_names.len()) {
                creator = creator.add_with_default::<OutputPortBagCountBoardEntry>(key);
            }
            for key in readers_of_an_output_port_keys(output_port_names.len()) {
                creator = creator.add_with_default::<ReadersOfAnOutputPortBoardEntry>(key);
            }
            creator = creator.add_with_default::<HelperProcessStepProgressBoardEntry>(
                HelperProcessLossCountBoardKey::STEP_PROGRESS,
            );
            creator = creator
                .add_with_default::<HelperProcessFunctionNodeCallBreadcrumbBoardEntry>(
                    HelperProcessLossCountBoardKey::FUNCTION_NODE_CALL_BREADCRUMB,
                );
            creator = creator.add_with_default::<HelperProcessFunctionNodeOverrunBoardEntry>(
                HelperProcessLossCountBoardKey::FUNCTION_NODE_OVERRUN,
            );
            creator = creator.add_with_default::<HelperProcessNodeTimingsBoardEntry>(
                HelperProcessLossCountBoardKey::NODE_TIMINGS,
            );
            creator = creator.add_with_default::<RunsOfANodeBySecondBoardEntry>(
                HelperProcessLossCountBoardKey::RUNS_OF_THE_NODE_BY_SECOND,
            );
            for &breadcrumb_number in &stateful_function_node_breadcrumb_numbers {
                creator = creator.add_with_default::<HelperProcessFunctionNodeStateBoardEntry>(
                    HelperProcessLossCountBoardKey::function_node_state(breadcrumb_number),
                );
            }
            for key in HelperProcessFinishedNodeRunsPageBoardEntry::keys() {
                creator =
                    creator.add_with_default::<HelperProcessFinishedNodeRunsPageBoardEntry>(key);
            }
            creator = add_the_entries_of_blocks_and_values(creator);
            for key in HelperProcessMessagesPageBoardEntry::keys() {
                creator = creator.add_with_default::<HelperProcessMessagesPageBoardEntry>(key);
            }
            creator.create().map_err(|refusal| {
                Error::Runtime(format!(
                    "could not create the loss-count board '{service_name}': {refusal:?}"
                ))
            })?
        };
        HelperProcessLossCountBoard::reading(
            service_name.to_string(),
            output_port_names,
            stateful_function_node_breadcrumb_numbers,
            service,
        )
    }

    /// Open the loss-count board a helper's parent created and named, as the
    /// one writer it admits.
    pub fn open_helper_process_loss_count_board_writer(
        &self,
        service_name: &str,
        output_port_names: &[String],
        stateful_function_node_breadcrumb_numbers: &[u32],
    ) -> Result<HelperProcessLossCountBoardWriter> {
        let service = {
            let node = self.opening_services()?;
            let iceoryx2_service_name = iceoryx2_service_name_of(service_name)?;
            node.service_builder(&iceoryx2_service_name)
                .blackboard_opener::<HelperProcessLossCountBoardKey>()
                .open()
                .map_err(|refusal| {
                    Error::Runtime(format!(
                        "could not open the loss-count board '{service_name}' its parent \
                         named: {refusal:?}"
                    ))
                })?
        };
        HelperProcessLossCountBoardWriter::writing(
            service_name.to_string(),
            output_port_names,
            stateful_function_node_breadcrumb_numbers,
            service,
        )
    }
}
