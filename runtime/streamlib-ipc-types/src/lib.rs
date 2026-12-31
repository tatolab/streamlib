// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Shared iceoryx2 payload types for cross-process IPC communication.
//!
//! A [`DataChannelSampleUserHeader`] rides every channel sample in its
//! iceoryx2 user header — numbering, stamp, length, group flag and a
//! [`DataChannelPayloadDescriptor`] — and the payload area carries nothing but
//! payload. Nothing on this wire names a message type, so a consumer handed a
//! payload it cannot read discovers that as a decode failure of the payload
//! itself, at its own read.
//!
//! Alongside the payload types, this crate owns the channel rules the host
//! and every language native must agree on byte-for-byte or silently drift:
//! [`decide_channel_egress_admission`] with its
//! [`emit_channel_egress_admission_tracing`] diagnostics (so the crate does
//! emit `tracing`).

mod bags_a_gap_in_the_numbering_says_were_lost;
mod bundle_frame_payload;
mod channel_chunk_ceilings;
mod channel_egress_admission;
mod channel_service_slot_limits;
mod data_channel_sample;
mod engine_owned_iceoryx2_domain;
mod frame_program_delta;
mod gpu_pool_claim_table;
#[cfg(all(target_os = "windows", not(loom)))]
mod gpu_pool_claim_table_file_mapping;
#[cfg(all(target_os = "macos", not(loom)))]
mod gpu_pool_claim_table_mach_memory_entry;
#[cfg(all(target_os = "linux", not(loom)))]
mod gpu_pool_claim_table_memfd;
#[cfg(all(any(target_os = "linux", target_os = "windows"), not(loom)))]
mod gpu_pool_claim_table_os_failure;
mod gpu_pool_slot_frame_descriptor_body;
mod helper_process_loss_count_board;
mod payload_descriptor_bodies;
mod port_key;
mod project_clock_board;
mod reserved_slot_reader;
pub use bags_a_gap_in_the_numbering_says_were_lost::BagsAGapInTheNumberingSaysWereLost;
pub use bundle_frame_payload::{
    BUNDLE_FRAME_BODY_USED_BYTES, BUNDLE_FRAME_ROW_BYTES, BUNDLE_FRAME_ROW_DESCRIPTOR_BODY_OFFSET,
    BUNDLE_FRAME_ROW_DESCRIPTOR_KIND_OFFSET, BUNDLE_FRAME_ROW_ELEMENT_INDEX_OFFSET,
    BUNDLE_FRAME_ROW_HOLDS_OFFSET, BUNDLE_FRAME_ROW_MEMBER_NAME_BYTES,
    BUNDLE_FRAME_ROW_MEMBER_NAME_OFFSET, BUNDLE_FRAME_ROW_PAYLOAD_ALIGNMENT_BYTES,
    BUNDLE_FRAME_ROW_PAYLOAD_BYTE_LEN_OFFSET, BUNDLE_FRAME_ROW_PAYLOAD_OFFSET_OFFSET,
    BundleFrameDescriptorBody, BundleFrameRefusal, BundleFrameRow, BundleFrameRowHolds,
    BundleFrameRowToPack, bundle_frame_of_rows, bundle_frame_row_table_of,
};
pub use channel_chunk_ceilings::{
    DEFAULT_EXPECTED_PAYLOAD_BYTES, TRUSTED_CHANNEL_CHUNK_CEILING_BYTES,
    UNTRUSTED_SESSION_CHANNEL_CHUNK_CEILING_BYTES, chunk_bytes_a_ceiling_sized_bag_takes,
    iceoryx2_sample_bytes_for_a_channel_frame, largest_channel_frame_bytes_under_a_chunk_ceiling,
};
pub use channel_egress_admission::{
    ChannelEgressAdmission, ChannelSegmentGrowth, ChannelTrustTier,
    decide_channel_egress_admission, emit_channel_egress_admission_tracing,
};
pub use channel_service_slot_limits::{
    MAX_DESTINATIONS_PER_CHANNEL, MAX_INBOUND_LINKS_PER_DESTINATION, MAX_PUBLISHERS_PER_CHANNEL,
    RESERVED_PUBLISHER_SUBSCRIBER_SLOTS_PER_CHANNEL,
};
pub use data_channel_sample::{
    BeatTickAMessageWasWrittenOn, DATA_CHANNEL_PAYLOAD_ALIGNMENT_BYTES,
    DATA_CHANNEL_PAYLOAD_DESCRIPTOR_BODY_BYTES, DATA_CHANNEL_SAMPLE_FLAG_CARRIES_A_BEAT_TICK,
    DATA_CHANNEL_SAMPLE_FLAG_STARTS_GROUP, DataChannelPayloadCacheLine,
    DataChannelPayloadDescriptor, DataChannelPayloadDescriptorKind,
    DataChannelSamplePayloadRefusal, DataChannelSampleUserHeader, MessageGroupBoundary,
    data_channel_payload_bytes_of, data_channel_payload_cache_lines_for,
};
pub use engine_owned_iceoryx2_domain::{
    ChannelDataServiceLoanedSample, ChannelDataServicePortFactory, ChannelDataServicePublisher,
    ChannelDataServiceSample, ChannelDataServiceSubscriber, ChannelReservedSlotSubscribeError,
    DeadNodeCleanupLockOfAnIceoryx2Domain, ICEORYX2_DOMAIN_ROOT_AND_PREFIX_BUDGET_BYTES,
    Iceoryx2DomainRefusal, Iceoryx2NodeOpeningServices,
    bind_an_iceoryx2_listener_outside_every_child_process_start, channel_data_service_builder,
    create_iceoryx2_node_in_domain, create_the_reserved_slot_subscriber_of,
    engine_owned_iceoryx2_prefix_for_this_user, iceoryx2_config_for_domain,
};
pub use frame_program_delta::{
    FRAME_PROGRAM_ANSWER_BYTES, FRAME_PROGRAM_ANSWER_EXPORTED_BODY_BYTES,
    FRAME_PROGRAM_ANSWER_EXPORTED_FRAMES, FRAME_PROGRAM_ANSWER_EXPORTED_OFFSET,
    FRAME_PROGRAM_ANSWER_GPU_TIMES, FRAME_PROGRAM_ANSWER_GPU_TIMES_OFFSET,
    FRAME_PROGRAM_ANSWER_IMPORTS_READ_OFFSET, FRAME_PROGRAM_ANSWER_NAMES_NONE,
    FRAME_PROGRAM_ANSWER_PIXEL_BUFFERS_READ, FRAME_PROGRAM_ANSWER_PIXEL_BUFFERS_READ_OFFSET,
    FRAME_PROGRAM_ANSWER_WHOLE_TICK_PASS, FRAME_PROGRAM_DELTA_ARENA_BYTES,
    FRAME_PROGRAM_DELTA_ARENA_OFFSET, FRAME_PROGRAM_DELTA_ARENA_VALUE_ALIGNMENT_BYTES,
    FRAME_PROGRAM_DELTA_BYTES, FRAME_PROGRAM_DELTA_ENABLE_BITS,
    FRAME_PROGRAM_DELTA_FLAG_NAMES_A_BEAT_TICK, FRAME_PROGRAM_DELTA_HISTORIES,
    FRAME_PROGRAM_DELTA_HISTORY_RESET_OFFSET, FRAME_PROGRAM_DELTA_IMPORTED_OFFSET,
    FRAME_PROGRAM_DELTA_IMPORTED_SLOTS, FRAME_PROGRAM_DELTA_MESSAGES_OFFSET,
    FRAME_PROGRAM_DRAW_COUNTS_BYTES, FRAME_PROGRAM_GROUP_COUNT_BYTES,
    FRAME_PROGRAM_VIEWPORT_SCISSOR_BYTES, FrameProgramAnsweredExportedFrame,
    FrameProgramAnsweredGpuTime, FrameProgramArenaValue, FrameProgramDelta,
    FrameProgramDeltaImportedSlot, FrameProgramDrawCounts, FrameProgramGroupCount,
    FrameProgramPassEnableBits, FrameProgramTickAnswered, FrameProgramTickOutcome,
    FrameProgramTickRefusal, FrameProgramViewportScissor, UnknownFrameProgramCode,
};
pub use gpu_pool_claim_table::{
    GPU_POOL_CLAIM_TABLE_BYTES, GPU_POOL_CLAIM_TABLE_CLAIMANT_COLUMNS,
    GPU_POOL_CLAIM_TABLE_RETIRING_GENERATION_BIT, GPU_POOL_CLAIM_TABLE_ROW_BYTES,
    GPU_POOL_CLAIM_TABLE_ROW_CLAIM_COUNTS_OFFSET, GPU_POOL_CLAIM_TABLE_ROW_LEASE_NUMBER_OFFSET,
    GPU_POOL_CLAIM_TABLE_ROW_PUBLISHED_GENERATION_OFFSET, GPU_POOL_CLAIM_TABLE_ROWS,
    GpuPoolClaimTableRow, GpuPoolClaimantColumn, GpuPoolFrameRecycled, GpuPoolSlotRehandTest,
};
#[cfg(all(target_os = "windows", not(loom)))]
pub use gpu_pool_claim_table_file_mapping::GpuPoolClaimTableFileMapping;
#[cfg(all(target_os = "macos", not(loom)))]
pub use gpu_pool_claim_table_mach_memory_entry::GpuPoolClaimTableMachMemoryEntry;
#[cfg(all(target_os = "linux", not(loom)))]
pub use gpu_pool_claim_table_memfd::GpuPoolClaimTableMemfd;
pub use gpu_pool_slot_frame_descriptor_body::{
    GPU_POOL_SLOT_FRAME_BODY_GENERATION_OFFSET, GPU_POOL_SLOT_FRAME_BODY_IMAGE_LAYOUT_OFFSET,
    GPU_POOL_SLOT_FRAME_BODY_POOL_OFFSET, GPU_POOL_SLOT_FRAME_BODY_SLOT_OFFSET,
    GPU_POOL_SLOT_FRAME_BODY_TIMELINE_VALUE_OFFSET, GPU_POOL_SLOT_FRAME_BODY_USED_BYTES,
    GpuPoolSlotFrameDescriptorBody,
};
pub use helper_process_loss_count_board::{
    A_BLOCK_OF_A_HELPERS_NODE, A_BLOCK_OF_A_HELPERS_NODE_THAT_RAISED,
    A_MESSAGE_A_HELPERS_NODE_READ, A_MESSAGE_A_HELPERS_NODE_SENT, A_VALUE_OF_A_HELPERS_NODE,
    BLOCKS_AND_VALUES_A_BOARD_PAGE_HOLDS, BLOCKS_AND_VALUES_PAGES_A_BOARD_HOLDS,
    BLOCKS_UNDER_WAY_A_BOARD_HOLDS,
    BREADCRUMB_NUMBER_OF_THE_FUNCTION_NODE_A_HELPER_RUNS_AS_A_STANDALONE_NODE,
    BYTES_ONE_NAME_A_NODE_GIVES_HOLDS, BYTES_ONE_NAME_OF_A_MESSAGES_WAY_HOLDS,
    ContentReadAtOneMoment, ContentReadInOneSecond, ContentReadOnOneLink, CountOfEachLengthOfTime,
    FINISHED_NODE_RUN_ON_AN_INTERVAL_OF_ITS_OWN, FINISHED_NODE_RUN_ON_NO_TICK,
    FINISHED_NODE_RUN_ON_THE_PROJECTS_BEAT, FINISHED_NODE_RUN_ON_THE_PROJECTS_STEPS,
    FINISHED_NODE_RUNS_A_BOARD_PAGE_HOLDS, FINISHED_NODE_RUNS_PAGES_A_BOARD_HOLDS,
    FUNCTION_NODE_CALLS_OVERRUNNING_THE_FRAME_INTERVAL_BEFORE_IT_IS_NAMED,
    HelperProcessBlockOrValueOfItsNode, HelperProcessBlocksAndValuesPageBoardEntry,
    HelperProcessFinishedNodeRun, HelperProcessFinishedNodeRunsPageBoardEntry,
    HelperProcessFunctionNodeCallBreadcrumbBoardEntry, HelperProcessFunctionNodeOverrunBoardEntry,
    HelperProcessFunctionNodeStateBoardEntry, HelperProcessLossCountBoardKey,
    HelperProcessMessageOfItsNode, HelperProcessMessagesPageBoardEntry,
    HelperProcessNameOfABlockOrValueBoardEntry, HelperProcessNodeTimingsBoardEntry,
    HelperProcessStepProgressBoardEntry, InboundLinkLossCountBoardSlot,
    MESSAGES_A_BOARD_PAGE_HOLDS, MESSAGES_A_HELPERS_NODE_LOST, MESSAGES_A_HELPERS_NODE_PASSED_OVER,
    MESSAGES_PAGES_A_BOARD_HOLDS, MESSAGES_PAST_THE_MOST_RECORDED_OF_A_RUN,
    MessagesOfOneLinkAtItsReader, NAMED_TIMINGS_ONE_NODE_TIMINGS_BOARD_ENTRY_HOLDS,
    NAMES_OF_BLOCKS_AND_VALUES_A_BOARD_HOLDS, OutputPortBagCountBoardEntry,
    READERS_ONE_OUTPUT_PORT_HAS_AT_MOST, ReaderOfAnOutputPort, ReadersOfAnOutputPortBoardEntry,
    RunOfANodeToCount, RunsOfANodeBySecondBoardEntry, RunsOfANodeInOneSecond,
    STATE_VALUES_ONE_FUNCTION_NODE_STATE_BOARD_ENTRY_HOLDS,
};
pub use payload_descriptor_bodies::{
    ARRAY_FRAME_ATTRIBUTE_DTYPE_BYTES, ARRAY_FRAME_ATTRIBUTE_MAX_DIMENSIONS,
    ARRAY_FRAME_ATTRIBUTE_NAME_BYTES, ARRAY_FRAME_ATTRIBUTE_ROW_BYTES,
    ARRAY_FRAME_ATTRIBUTE_ROW_CPU_DATA_BYTE_LEN_OFFSET,
    ARRAY_FRAME_ATTRIBUTE_ROW_CPU_DATA_OFFSET_OFFSET,
    ARRAY_FRAME_ATTRIBUTE_ROW_DIMENSION_COUNT_OFFSET, ARRAY_FRAME_ATTRIBUTE_ROW_DTYPE_OFFSET,
    ARRAY_FRAME_ATTRIBUTE_ROW_GPU_POOL_SLOT_OFFSET, ARRAY_FRAME_ATTRIBUTE_ROW_RESIDENCY_OFFSET,
    ARRAY_FRAME_ATTRIBUTE_ROW_SHAPE_OFFSET, ARRAY_FRAME_CPU_DATA_ALIGNMENT_BYTES,
    ArrayFrameAttributeResidency, ArrayFrameAttributeRow, ArrayFrameAttributeTableRefusal,
    ArrayFrameCpuAttributeToPack, ArrayFrameDescriptorBody,
    CHANNELS_BLOCK_BODY_CHANNEL_COUNT_OFFSET, CHANNELS_BLOCK_BODY_SAMPLE_RATE_OFFSET,
    CHANNELS_BLOCK_BODY_SAMPLE_TYPE_OFFSET, CHANNELS_BLOCK_BODY_SAMPLES_PER_CHANNEL_OFFSET,
    CHANNELS_BLOCK_BODY_START_SAMPLE_OFFSET, CHANNELS_BLOCK_BODY_USED_BYTES,
    ChannelsBlockDescriptorBody, ChannelsBlockSampleType, IMAGE_FRAME_BODY_COLOR_OFFSET,
    IMAGE_FRAME_BODY_COLOR_SPACE_OFFSET, IMAGE_FRAME_BODY_FORMAT_OFFSET,
    IMAGE_FRAME_BODY_HEIGHT_OFFSET, IMAGE_FRAME_BODY_USED_BYTES, IMAGE_FRAME_BODY_WIDTH_OFFSET,
    IMAGE_FRAME_NAMES_NO_COLOR_SPACE, ImageFrameDescriptorBody, ImageFrameH273Color,
    PACKETS_UNIT_BODY_CODEC_BYTES, PacketsUnitCodecNameDoesNotFit, PacketsUnitDescriptorBody,
    RECORDS_MESSAGE_MAXIMUM_ENCODED_BYTES, array_frame_attribute_table_of,
    array_frame_cpu_data_offsets, array_frame_payload_of_cpu_attributes,
};
pub use port_key::{MAX_PORT_KEY_SIZE, PortKey, PortKeyError};
pub use project_clock_board::{
    PROJECT_BEAT_DRIVEN_BY_DEVICE_FRAMES, PROJECT_BEAT_DRIVEN_BY_ITS_TIMER,
    PROJECT_BEAT_DRIVEN_BY_ITS_TIMER_UNTIL_ITS_SOURCE_DELIVERS,
    PROJECT_BEAT_DRIVEN_BY_PRESENTATIONS, PROJECT_CLOCK_BOARD_MODE_REAL,
    PROJECT_CLOCK_BOARD_MODE_SCALED, PROJECT_CLOCK_BOARD_MODE_STEPPED, ProjectClockBoardBeatTick,
    ProjectClockBoardEntry, ProjectClockBoardKey, ProjectPerformanceRecordingBoardEntry,
    ProjectRenderSubmissionsBoardEntry, RECENT_BEAT_TICKS_ON_A_PROJECT_CLOCK_BOARD,
};
pub use reserved_slot_reader::{
    LossTallyOfAReservedSlotReader, MessageReadFromAReservedSlot, OUTPUT_PORT_VIEWER_RING_DEPTH,
    OutputPortViewerReader, OutputPortViewerSubscribeRefusal, OutputPortViewerWake,
    SAMPLES_ONE_VIEWER_READ_TAKES_AT_MOST,
};
pub use streamlib_runtime_client_contract::local_api_wire_contract::OutputPortViewerReads;

/// A claim table's rows in memory every interpreter handed the table maps:
/// a sealed memfd on Linux.
#[cfg(all(target_os = "linux", not(loom)))]
pub type GpuPoolClaimTableSharedRows = GpuPoolClaimTableMemfd;
/// A claim table's rows in memory every interpreter handed the table maps:
/// a Mach memory entry on macOS.
#[cfg(all(target_os = "macos", not(loom)))]
pub type GpuPoolClaimTableSharedRows = GpuPoolClaimTableMachMemoryEntry;
/// A claim table's rows in memory every interpreter handed the table maps:
/// an unnamed file mapping on Windows.
#[cfg(all(target_os = "windows", not(loom)))]
pub type GpuPoolClaimTableSharedRows = GpuPoolClaimTableFileMapping;
