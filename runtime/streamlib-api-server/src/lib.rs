// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

mod asset_media_facts_reads;
mod axum_router_served_until_stopped;
mod comp_graph_transaction_executor;
mod control_json_rpc_adapter;
mod control_operation_dispatcher;
mod control_operations_on_comp_graph_history;
mod control_operations_on_external_controls;
mod control_operations_on_loaded_projects;
mod control_operations_on_new_projects;
mod control_operations_on_node_type_groups;
mod control_operations_on_node_types;
mod control_operations_on_one_project;
mod control_operations_on_pending_changes;
mod control_operations_on_performance_recordings;
mod control_operations_on_project_archives;
mod control_operations_on_project_assets;
mod control_operations_on_project_code;
mod control_operations_on_project_dependencies;
mod control_operations_on_project_files;
mod control_operations_on_project_node_types;
mod control_operations_on_project_views;
mod control_operations_on_the_projects_ocio;
#[cfg(test)]
mod control_plane_stub_support;
mod control_rest_adapter;
mod control_subscriptions_of_one_connection;
mod external_controls_of_this_runtime;
mod first_party_package_moves_recorded_in_the_open_projects;
mod handlers;
mod link_candidates_checked_before_one_is_made;
mod link_checked_before_it_is_made;
mod local_api_served_for_an_engine;
mod local_api_socket;
mod loopback_http_listener;
mod mcp;
mod mcp_agent_tools;
mod mcp_project_action_resources;
mod mcp_project_change_feed;
mod mcp_resources;
#[cfg(any(windows, test))]
mod mcp_stdio_stream_ended_by_a_byte;
mod mcp_stdio_upgrade;
mod module_archive_releases_up_to_this_runtime;
mod module_archives_fetched_over_https;
mod new_node_file_template;
mod node_type_groups_of_a_project;
mod node_ui_element_template;
mod notifications_sent_at_most_once_each_interval;
mod one_control_call_answered;
#[cfg(test)]
mod project_asset_tools_tests;
mod project_node_types_followed_for_changes;
#[cfg(test)]
mod project_tools_over_a_real_engine_tests;
mod refusal_code_and_place;
#[cfg(test)]
mod two_projects_in_one_engine_tests;

pub use external_controls_of_this_runtime::WhereExternalControlsAreKept;
pub use local_api_served_for_an_engine::{
    LocalApiServedForAnEngine, serve_the_local_api_for_an_engine,
};
pub use loopback_http_listener::{
    ControlWebSocketRouteForTheLoopbackListener, LoopbackHttpListenerServedForAnEngine,
    serve_the_loopback_http_listener,
};
pub use module_archive_releases_up_to_this_runtime::commit_a_created_project_with_its_modules_as_imports;
