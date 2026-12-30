// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

mod component_graph_renders;
mod component_map;
mod computed_value_build_diagnostics;
mod device_matched_audio_window_contracts_component;
mod function_node_host_component;
mod function_node_promoted_to_its_own_process_component;
mod function_node_ran_compiled_component;
mod iceoryx2_services_held_open_for_link_component;
mod link_carried_through_the_function_node_pool_component;
mod link_pin_types_differ_component;
mod link_read_through_the_reader_of_its_function_node_island_component;
mod link_state_component;
mod node_failure;
mod node_graphics_time;
mod node_instance_component;
mod node_metrics;
mod node_ready_barrier_component;
mod node_timings;
mod out_of_process_link_wire_replies_component;
mod out_of_process_link_wiring_component;
mod pending_deletion_component;
mod shader_node_fused_group_component;
mod shutdown_channel_component;
mod source_side_held_open_for_a_reader_outside_its_project;
mod state_component;
mod step_progress_of_one_node_component;
mod thread_handle_component;
mod whether_a_node_works_on_the_gpu;

pub use component_graph_renders::GraphRenders;
pub use component_map::{
    ComponentMap, ComponentRenderer, LinkComponent, NodeComponent, StorableComponent,
    default_component_renderers, default_components,
};
pub(crate) use computed_value_build_diagnostics::{
    BuildsOfAComputedValueShown, BuildsOfItsComputedValues, ComputedValueBuildsItsHelperReports,
    FirstBuildsOfItsComputedValues,
};
pub use device_matched_audio_window_contracts_component::DeviceMatchedAudioWindowContractsComponent;
pub use function_node_host_component::FunctionNodeHostComponent;
pub use function_node_promoted_to_its_own_process_component::{
    FunctionNodePromotedToItsOwnProcessComponent, FunctionNodePromotionOutOfItsReadersIslands,
};
pub(crate) use function_node_ran_compiled_component::HowOneReadersHelperRanEachFunctionNode;
pub use function_node_ran_compiled_component::{
    FunctionNodeRanCompiledComponent, HowItsHelpersRanAFunctionNode,
};
pub use iceoryx2_services_held_open_for_link_component::Iceoryx2ServicesHeldOpenForLinkComponent;
pub use link_carried_through_the_function_node_pool_component::LinkCarriedThroughTheFunctionNodePoolComponent;
pub(crate) use link_pin_types_differ_component::LinkPinTypesDifferComponent;
pub use link_read_through_the_reader_of_its_function_node_island_component::{
    LinkReadThroughTheReaderOfItsFunctionNodeIslandComponent,
    ReadOfALinkByTheReaderOfAFunctionNodeIsland,
};
pub use link_state_component::LinkStateComponent;
pub(crate) use node_failure::the_kind_of_a_device_refusal;
pub use node_failure::{NodeFailure, NodeFailureCause};
pub use node_graphics_time::{
    GraphicsTimeMeasuredOfANode, GraphicsTimeOfANode, TimesOverTheLastSeconds,
};
pub use node_instance_component::NodeInstanceComponent;
pub use node_metrics::{LossCountsOfPortsInThisProcess, NodeLossCounts, NodeMetrics};
pub use node_ready_barrier_component::{NodeReadyBarrierComponent, NodeReadyBarrierHandle};
pub use node_timings::{
    NODE_TIMINGS_AVERAGED_OVER_NS, NODE_TIMINGS_SHOWN_FOR_NS, NodeTimingsAveragedOverASecond,
    NodeTimingsReportedInThisProcess, node_timings_taken_at_are_still_shown,
};
pub use out_of_process_link_wire_replies_component::{
    OutOfProcessLinkWireProgress, OutOfProcessLinkWireRepliesComponent,
};
pub(crate) use out_of_process_link_wiring_component::NodeInstanceWithItsOutOfProcessLinkWiring;
pub use out_of_process_link_wiring_component::OutOfProcessLinkWiringComponent;
pub use pending_deletion_component::PendingDeletionComponent;
pub use shader_node_fused_group_component::{
    ShaderNodeFusedGroupComponent, ShaderNodeFusedGroupOfAnIsland,
};
pub use shutdown_channel_component::ShutdownChannelComponent;
pub(crate) use source_side_held_open_for_a_reader_outside_its_project::{
    SourceSideHeldOpenForAReaderOutsideItsProject, SourceSideOfALinkWiredOn,
};
pub use state_component::{
    HelperProcessRestartRecord, HelperProcessRestartsComponent, NodeContents,
    NodeContentsComponent, NodeFailureReasonComponent, NodeNotReadyBecauseComponent,
    ObservableNodeState, ProcessRaisingBecauseComponent, StateComponent,
};
pub use step_progress_of_one_node_component::{
    HowItRunsOnTheBeat, StepProgressCallbackInFlight, StepProgressOfOneNode,
    StepProgressOfOneNodeComponent, StepProgressReadingOfOneNode,
};
pub use thread_handle_component::ThreadHandleComponent;
pub(crate) use whether_a_node_works_on_the_gpu::WhetherANodeWorksOnTheGpu;
