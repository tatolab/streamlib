// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Shared test scaffolding for the control plane's two front ends and for
//! the tests that assert on what it logs.

/// The viewer a control-plane stub never opens.
macro_rules! every_reserved_slot_reader_is_unreachable {
    ($surface:literal) => {
        fn open_a_viewer_of_an_output_port(
            &self,
            node_id: String,
            port_name: String,
            _process_id_of_the_viewer: Option<u32>,
        ) -> ::streamlib::sdk::runtime::BoxFuture<
            '_,
            ::streamlib::sdk::error::Result<::streamlib::sdk::runtime::OutputPortViewerHeldOpen>,
        > {
            Box::pin(async move {
                Err(::streamlib::sdk::error::Error::Link(format!(
                    "the stub project runs no node `{node_id}`, so port `{port_name}` has \
                     nothing to view"
                )))
            })
        }
        fn open_a_viewer_of_an_output_port_through_a_display_view(
            &self,
            node_id: String,
            port_name: String,
            process_id_of_the_viewer: Option<u32>,
            _display_view: ::streamlib_runtime_client_contract::local_api_wire_contract::DisplayViewAViewerAsksFor,
        ) -> ::streamlib::sdk::runtime::BoxFuture<
            '_,
            ::streamlib::sdk::error::Result<::streamlib::sdk::runtime::OutputPortViewerHeldOpen>,
        > {
            self.open_a_viewer_of_an_output_port(node_id, port_name, process_id_of_the_viewer)
        }
        fn the_running_view_node_a_panel_writes(
            &self,
            node_id: String,
            port_name: String,
            _value: ::serde_json::Value,
        ) -> ::streamlib::sdk::runtime::BoxFuture<'_, ::streamlib::sdk::error::Result<::uuid::Uuid>>
        {
            Box::pin(async move {
                Err(::streamlib::sdk::error::Error::Link(format!(
                    "the stub project runs no view node `{node_id}`, so its output `{port_name}` \
                     takes no value"
                )))
            })
        }

        fn the_top_level_graph_input_declaring(
            &self,
            input_name: String,
            _comp: Option<String>,
        ) -> ::streamlib::sdk::runtime::BoxFuture<
            '_,
            ::streamlib::sdk::error::Result<
                ::streamlib::sdk::runtime::TopLevelGraphInputDeclaringACompInput,
            >,
        > {
            Box::pin(async move {
                Err(::streamlib::sdk::error::Error::NodeNotFound(format!(
                    "the stub project has no input `{input_name}`; its inputs are none"
                )))
            })
        }
    };
}
pub(crate) use every_reserved_slot_reader_is_unreachable;

/// Implement every graph-mutating [`RuntimeOperations`] method, and the one
/// project's own shutdown request, as `unreachable!`, naming `$surface`
/// (`"route"` / `"tool"`) in each graph-mutation panic.
///
/// The trait still declares these — the runtime API is not what the pivot
/// changed — but no route and no tool may reach one. A stub that answered them
/// permissively would let a regrown surface pass its test; this makes it fail.
///
/// Both front ends' stubs expand this so adding a `RuntimeOperations` method is
/// one edit rather than two silently-diverging ones. The panic fires on call
/// rather than on poll, because these return `BoxFuture` from a non-async fn.
macro_rules! graph_mutation_ops_are_unreachable {
    ($surface:literal) => {
        fn add_node_async(
            &self,
            _spec: ::streamlib::sdk::nodes::NodeSpec,
        ) -> ::streamlib::sdk::runtime::BoxFuture<
            '_,
            ::streamlib::sdk::error::Result<::streamlib::sdk::runtime::NodeInTheGraph>,
        > {
            unreachable!(concat!(
                "the control plane serves no node-creation ",
                $surface
            ))
        }
        fn the_node_named(
            &self,
            _node_name: &str,
        ) -> ::streamlib::sdk::error::Result<::streamlib::sdk::runtime::NodeInTheGraph> {
            unreachable!(concat!(
                "the control plane serves no node lookup ",
                $surface
            ))
        }
        fn remove_node_async(
            &self,
            _node_run_id: ::streamlib::sdk::graph::NodeRunId,
        ) -> ::streamlib::sdk::runtime::BoxFuture<'_, ::streamlib::sdk::error::Result<()>> {
            unreachable!(concat!(
                "the control plane serves no node-removal ",
                $surface
            ))
        }
        fn connect_async(
            &self,
            _from: ::streamlib::sdk::graph::OutputLinkPortRef,
            _to: ::streamlib::sdk::graph::InputLinkPortRef,
        ) -> ::streamlib::sdk::runtime::BoxFuture<
            '_,
            ::streamlib::sdk::error::Result<::streamlib::sdk::graph::LinkUniqueId>,
        > {
            unreachable!(concat!("the control plane serves no connect ", $surface))
        }
        fn disconnect_async(
            &self,
            _link_id: ::streamlib::sdk::graph::LinkUniqueId,
        ) -> ::streamlib::sdk::runtime::BoxFuture<'_, ::streamlib::sdk::error::Result<()>> {
            unreachable!(concat!("the control plane serves no disconnect ", $surface))
        }
        fn reconcile_each_comp_fragment_to_the_comp_it_references_live(
            &self,
        ) -> ::streamlib::sdk::runtime::BoxFuture<'_, ::streamlib::sdk::error::Result<()>> {
            unreachable!(concat!("the control plane serves no graph edit ", $surface))
        }
        fn what_a_live_connect_makes_of_the_link(
            &self,
            _link: &::streamlib_project_repository::CompGraphDocumentLink,
        ) -> ::streamlib::sdk::error::Result<::streamlib::sdk::runtime::WhatALiveConnectMakesOfALink> {
            unreachable!(concat!("the control plane serves no graph edit ", $surface))
        }
        fn the_verdict_of_a_link_between_two_running_nodes(
            &self,
            _link: &::streamlib_project_repository::CompGraphDocumentLink,
        ) -> ::std::option::Option<::streamlib::sdk::descriptors::PinLinkVerdict> {
            None
        }
        fn the_verdict_of_a_link_between_two_node_types(
            &self,
            _from: ::streamlib::sdk::runtime::PortOfANodeOfAType<'_>,
            _to: ::streamlib::sdk::runtime::PortOfANodeOfAType<'_>,
        ) -> ::std::option::Option<::streamlib::sdk::descriptors::PinLinkVerdict> {
            None
        }
        fn what_a_live_connect_makes_of_links_with_node_types_ports<'a>(
            &'a self,
            _held: &'a ::streamlib_project_repository::CompGraphDocumentLinkEnd,
            _held_direction: ::streamlib::sdk::error::PortDirection,
            _node_types_ports: &'a [::streamlib::sdk::runtime::ANodeTypesPort<'a>],
        ) -> ::streamlib::sdk::runtime::BoxFuture<'a, ::streamlib::sdk::error::Result<::std::vec::Vec<::streamlib::sdk::error::Result<::streamlib::sdk::runtime::WhatALiveConnectMakesOfALink>>>> {
            unreachable!(concat!("the control plane serves no graph edit ", $surface))
        }
        fn what_a_connect_makes_of_each_link_at_a_placed_level(
            &self,
            _level: &::streamlib_project_repository::CompGraphDocument,
            _links: &[::streamlib_project_repository::CompGraphDocumentLink],
        ) -> ::std::vec::Vec<::streamlib::sdk::error::Result<::streamlib::sdk::runtime::WhatALiveConnectMakesOfALink>> {
            unreachable!(concat!("the control plane serves no graph edit ", $surface))
        }
        fn the_live_graph_takes_the_operation_only_as_drawn(
            &self,
            _graph_operation: &::streamlib_project_repository::CompGraphOperation,
        ) -> bool {
            unreachable!(concat!("the control plane serves no graph edit ", $surface))
        }
        fn the_name_a_node_added_with_none_takes(
            &self,
            _node_type: &str,
            _names_at_the_level: &::std::collections::HashSet<String>,
        ) -> ::streamlib::sdk::error::Result<String> {
            unreachable!(concat!("the control plane serves no graph edit ", $surface))
        }
        fn refuse_a_node_a_live_add_would_refuse(
            &self,
            _node_type: &str,
            _node_name: &str,
            _input_values: &::serde_json::Map<String, ::serde_json::Value>,
        ) -> ::streamlib::sdk::runtime::BoxFuture<'_, ::streamlib::sdk::error::Result<()>> {
            unreachable!(concat!("the control plane serves no graph edit ", $surface))
        }
        fn the_ports_a_node_type_declares(
            &self,
            _node_type: &str,
        ) -> ::std::option::Option<::streamlib::sdk::graph::GraphNodePorts> {
            unreachable!(concat!("the control plane serves no graph edit ", $surface))
        }
        fn the_pin_groups_a_node_type_declares(
            &self,
            _node_type: &str,
        ) -> ::std::vec::Vec<::streamlib::sdk::descriptors::PinGroupDescriptor> {
            unreachable!(concat!("the control plane serves no graph edit ", $surface))
        }
        fn refuse_an_input_value_its_input_does_not_take(
            &self,
            _node_type: &::streamlib::sdk::descriptors::NodeClassImportPath,
            _node_name: &str,
            _input_values_after_the_set: &::serde_json::Map<String, ::serde_json::Value>,
            _input: &str,
            _member: ::std::option::Option<&str>,
            _value: ::std::option::Option<&::serde_json::Value>,
        ) -> ::std::result::Result<(), ::streamlib::sdk::graph::input_values::InputValueRefusal> {
            unreachable!(concat!("the control plane serves no graph edit ", $surface))
        }
        fn set_input_values_live(
            &self,
            _sets: &[::streamlib::sdk::graph::input_values::InputValueToSetLive],
        ) -> ::std::result::Result<
            ::streamlib::sdk::graph::input_values::InputValuesSetLive,
            ::streamlib::sdk::graph::input_values::LiveInputValueSetRefusal,
        > {
            unreachable!(concat!("the control plane serves no graph edit ", $surface))
        }
        fn edit_the_contents_of_a_running_node(
            &self,
            _node: ::uuid::Uuid,
            _edit: &::serde_json::Map<::std::string::String, ::serde_json::Value>,
        ) -> ::streamlib::sdk::error::Result<
            ::serde_json::Map<::std::string::String, ::serde_json::Value>,
        > {
            unreachable!(concat!("the control plane serves no graph edit ", $surface))
        }
        fn apply_a_comp_graph_operation_live(
            &self,
            _graph_operation: ::streamlib_project_repository::CompGraphOperation,
        ) -> ::streamlib::sdk::runtime::BoxFuture<
            '_,
            ::streamlib::sdk::error::Result<::streamlib_project_repository::CompGraphOperation>,
        > {
            unreachable!(concat!("the control plane serves no graph edit ", $surface))
        }
        fn open_a_graph_edit_batch(
            self: ::std::sync::Arc<Self>,
        ) -> ::streamlib::sdk::error::Result<
            ::std::boxed::Box<dyn ::streamlib::sdk::runtime::GraphEditBatch>,
        > {
            unreachable!(concat!("the control plane serves no graph edit ", $surface))
        }
        fn add_node(
            &self,
            _spec: ::streamlib::sdk::nodes::NodeSpec,
        ) -> ::streamlib::sdk::error::Result<::streamlib::sdk::graph::NodeRunId> {
            unreachable!(concat!(
                "the control plane serves no node-creation ",
                $surface
            ))
        }
        fn remove_node(
            &self,
            _node_run_id: &::streamlib::sdk::graph::NodeRunId,
        ) -> ::streamlib::sdk::error::Result<()> {
            unreachable!(concat!(
                "the control plane serves no node-removal ",
                $surface
            ))
        }
        fn connect(
            &self,
            _from: ::streamlib::sdk::graph::OutputLinkPortRef,
            _to: ::streamlib::sdk::graph::InputLinkPortRef,
        ) -> ::streamlib::sdk::error::Result<::streamlib::sdk::graph::LinkUniqueId> {
            unreachable!(concat!("the control plane serves no connect ", $surface))
        }
        fn disconnect(
            &self,
            _link_id: &::streamlib::sdk::graph::LinkUniqueId,
        ) -> ::streamlib::sdk::error::Result<()> {
            unreachable!(concat!("the control plane serves no disconnect ", $surface))
        }
        fn request_this_projects_shutdown(
            &self,
            _reason: &str,
        ) -> ::streamlib::sdk::error::Result<()> {
            unreachable!(
                "the control plane never asks a project to shut down; `close_project` unloads it"
            )
        }
        fn request_a_function_node_promotion_out_of_the_islands_of_the_reader_it_crashed(
            &self,
            _function_node_id: &::streamlib::sdk::graph::NodeRunId,
            _reader_id: &::streamlib::sdk::graph::NodeRunId,
            _promotion_request_number: u64,
            _reason: &str,
        ) -> ::streamlib::sdk::error::Result<()> {
            unreachable!("only a reader's own host asks for a function node's promotion")
        }
        fn request_each_link_of_a_node_an_end_refused_be_wired_again(
            &self,
            _node_run_id: &::streamlib::sdk::graph::NodeRunId,
        ) -> ::streamlib::sdk::error::Result<()> {
            unreachable!("only a node's own host asks for its refused links to be wired again")
        }
    };
}

pub(crate) use graph_mutation_ops_are_unreachable;

/// The graph edits a front end applied live, in call order.
pub(crate) type RecordedGraphMutations =
    ::std::sync::Arc<::parking_lot::Mutex<Vec<::streamlib_project_repository::CompGraphOperation>>>;

/// The name the stub answers an `add_node` that named none with.
pub(crate) const STUB_ADDED_NODE_NAME: &str = "stub-added-node";

/// The name of the machine the stub runtime runs on, and the top-level
/// `machine` a test arms its graph with — the first part of an address.
pub(crate) const STUB_MACHINE_NAME: &str = "stub-machine";

/// The machine the stub runtime answers `this_machines_name` with, named
/// [`STUB_MACHINE_NAME`].
pub(crate) fn the_stub_machine() -> &'static ::streamlib::sdk::runtime::MachineName {
    static STUB_MACHINE: ::std::sync::OnceLock<::streamlib::sdk::runtime::MachineName> =
        ::std::sync::OnceLock::new();
    STUB_MACHINE.get_or_init(|| {
        ::streamlib::sdk::runtime::MachineName::from_a_hostname(STUB_MACHINE_NAME)
            .expect("the stub machine's name names something")
    })
}

/// The description a stub runtime answers `describe_runtime` with: a fixed
/// version, build id, uptime and own-log folder, [`STUB_MACHINE_NAME`], and no Tato Studio
/// Camera.
pub(crate) fn the_stub_runtimes_description()
-> ::streamlib_runtime_client_contract::local_api_wire_contract::DescribeRuntimeToolResult {
    ::streamlib_runtime_client_contract::local_api_wire_contract::DescribeRuntimeToolResult {
        version: "0.0.0-stub".to_owned(),
        build_id: "0.0.0-stub+unknown.stub".to_owned(),
        up_for_ms: 266_400_000,
        runtime_log_directory: Some(::std::path::PathBuf::from("/stub-state/logs")),
        machine: the_stub_machine().name().to_owned(),
        tato_studio_camera: ::streamlib_runtime_client_contract::local_api_wire_contract::TatoStudioCameraStateOnTheWire::NotCarried,
    }
}

/// The cameras a stub runtime lists: a built-in camera and a USB one, on a backend named
/// `stub-video`.
pub(crate) fn the_stub_machines_video_capture_devices()
-> ::streamlib_runtime_client_contract::local_api_wire_contract::ListVideoCaptureDevicesToolResult {
    use ::streamlib_runtime_client_contract::local_api_wire_contract::{
        ListVideoCaptureDevicesToolResult, VideoCaptureDeviceOnTheWire,
    };
    let a_camera = |id: &str, name: &str| VideoCaptureDeviceOnTheWire {
        id: id.to_owned(),
        name: name.to_owned(),
    };
    ListVideoCaptureDevicesToolResult {
        video_backend: "stub-video".to_owned(),
        devices: vec![
            a_camera("stub-built-in-camera", "Stub Built-in Camera"),
            a_camera("stub-usb-camera", "Stub USB Camera"),
        ],
    }
}

/// The audio capture devices a stub runtime lists: a microphone, the default output's monitor
/// and that output's own monitor, on a backend named `stub-audio`.
pub(crate) fn the_stub_machines_audio_capture_devices()
-> ::streamlib_runtime_client_contract::local_api_wire_contract::ListAudioCaptureDevicesToolResult {
    use ::streamlib_runtime_client_contract::local_api_wire_contract::{
        AudioCaptureDeviceKindOnTheWire, AudioCaptureDeviceOnTheWire,
        DEFAULT_OUTPUT_MONITOR_DEVICE_ID, ListAudioCaptureDevicesToolResult,
    };
    let a_device = |id: &str, name: &str, kind| AudioCaptureDeviceOnTheWire {
        id: id.to_owned(),
        name: name.to_owned(),
        kind,
    };
    ListAudioCaptureDevicesToolResult {
        audio_backend: "stub-audio".to_owned(),
        devices: vec![
            a_device(
                "stub-microphone",
                "Stub Microphone",
                AudioCaptureDeviceKindOnTheWire::Input,
            ),
            a_device(
                DEFAULT_OUTPUT_MONITOR_DEVICE_ID,
                "What the default output plays (now Monitor of Stub Speakers)",
                AudioCaptureDeviceKindOnTheWire::OutputMonitor,
            ),
            a_device(
                "stub-speakers.monitor",
                "Monitor of Stub Speakers",
                AudioCaptureDeviceKindOnTheWire::OutputMonitor,
            ),
        ],
    }
}

/// The one project a stub runtime loads: the stub itself.
pub(crate) const STUB_PROJECT_ID: &str = "stub-project";

/// The comp asset the stub's one comp runs.
pub(crate) const STUB_COMP_ASSET: ::uuid::Uuid =
    ::uuid::Uuid::from_u128(0x57ab_0000_0000_0000_0000_0000_0001);

/// The project the stub's one project is of.
pub(crate) const STUB_PROJECT: ::uuid::Uuid =
    ::uuid::Uuid::from_u128(0x57ab_0000_0000_0000_0000_0000_0002);

/// Where the stub's one project's project lives.
pub(crate) const STUB_PROJECT_DIRECTORY: &str = "/stub-project";

/// Refuse a call naming a project other than [`STUB_PROJECT_ID`], in the
/// engine's words.
pub(crate) fn refuse_a_project_the_stub_runtime_does_not_load(
    project_id: &str,
) -> ::streamlib::sdk::error::Result<()> {
    match project_id {
        STUB_PROJECT_ID => Ok(()),
        other => Err(::streamlib::sdk::error::Error::NotFound(format!(
            "no project named `{other}` is loaded in this runtime. Loaded: {STUB_PROJECT_ID}"
        ))),
    }
}

/// The identity the stub project is loaded under, one for the whole test process.
pub(crate) fn the_stub_projects_loaded_identity() -> ::streamlib::sdk::pubsub::LoadedProjectIdentity
{
    static THE_STUB_PROJECTS_LOADED_IDENTITY: ::std::sync::OnceLock<
        ::streamlib::sdk::pubsub::LoadedProjectIdentity,
    > = ::std::sync::OnceLock::new();
    THE_STUB_PROJECTS_LOADED_IDENTITY
        .get_or_init(|| ::streamlib::sdk::pubsub::LoadedProjectIdentity {
            runtime_id: STUB_MACHINE_NAME.to_owned(),
            project_id: STUB_PROJECT_ID.to_owned(),
            project_tag: ::streamlib::sdk::runtime::LoadedProjectTag::next_in_this_process()
                .expect("a project tag is left for the stub project"),
        })
        .clone()
}

/// The refusal every project action meets on a stub runtime, which loads its
/// one project and no other.
pub(crate) fn the_stub_runtime_takes_no_project_action(
    action: &str,
) -> ::streamlib::sdk::error::Error {
    ::streamlib::sdk::error::Error::Runtime(format!(
        "`{action}` was refused: the stub runtime loads `{STUB_PROJECT_ID}` and takes no project \
         action"
    ))
}

/// Implement [`OperationsOnTheProjectsLoadedInThisRuntime`] for a stub
/// `RuntimeOperations` type as a runtime described by
/// [`the_stub_runtimes_description`] that loads one project, the stub:
/// every call naming it reaches a clone of the stub (whose state is shared
/// behind `Arc`s); the node catalog is the native registry's,
/// and its interpreter described nothing; the stub project's log holds no
/// record; it lists as running and carries no sample, every project action is refused, and, handed no uv, it locks
/// no project's requirements.
///
/// [`OperationsOnTheProjectsLoadedInThisRuntime`]: ::streamlib::sdk::runtime::OperationsOnTheProjectsLoadedInThisRuntime
macro_rules! a_stub_runtime_loading_this_stub_as_its_only_project {
    ($stub_type:ty) => {
        impl ::streamlib::sdk::runtime::OperationsOnTheProjectsLoadedInThisRuntime for $stub_type {
            fn this_machines_name(&self) -> &::streamlib::sdk::runtime::MachineName {
                $crate::control_plane_stub_support::the_stub_machine()
            }
            fn describe_this_runtime(
                &self,
            ) -> ::streamlib_runtime_client_contract::local_api_wire_contract::DescribeRuntimeToolResult
            {
                $crate::control_plane_stub_support::the_stub_runtimes_description()
            }
            fn list_audio_capture_devices(
                &self,
            ) -> ::streamlib::sdk::error::Result<
                ::streamlib_runtime_client_contract::local_api_wire_contract::ListAudioCaptureDevicesToolResult,
            > {
                Ok($crate::control_plane_stub_support::the_stub_machines_audio_capture_devices())
            }
            fn list_video_capture_devices(
                &self,
            ) -> ::streamlib::sdk::error::Result<
                ::streamlib_runtime_client_contract::local_api_wire_contract::ListVideoCaptureDevicesToolResult,
            > {
                Ok($crate::control_plane_stub_support::the_stub_machines_video_capture_devices())
            }
            fn runtime_operations_of_the_project_a_call_names(
                &self,
                project_id: &str,
            ) -> ::streamlib::sdk::error::Result<
                ::std::sync::Arc<dyn ::streamlib::sdk::runtime::RuntimeOperations>,
            > {
                $crate::control_plane_stub_support::refuse_a_project_the_stub_runtime_does_not_load(
                    project_id,
                )?;
                Ok(::std::sync::Arc::new(self.clone()))
            }
            fn the_projects_to_read_or_edit(
                &self,
                project_ids: &[String],
            ) -> ::streamlib::sdk::error::Result<::streamlib::sdk::runtime::ProjectsToReadOrEdit<'_>>
            {
                let mut runtime_operations_of_each_project = ::std::collections::HashMap::new();
                for project_id in project_ids {
                    $crate::control_plane_stub_support::refuse_a_project_the_stub_runtime_does_not_load(
                        project_id,
                    )?;
                    runtime_operations_of_each_project.insert(
                        project_id.clone(),
                        ::std::sync::Arc::new(self.clone())
                            as ::std::sync::Arc<dyn ::streamlib::sdk::runtime::RuntimeOperations>,
                    );
                }
                Ok(::streamlib::sdk::runtime::ProjectsToReadOrEdit::of_projects_each_loaded(
                    runtime_operations_of_each_project,
                ))
            }
            fn loaded_project_identity_of_the_project_a_call_names(
                &self,
                project_id: &str,
            ) -> ::streamlib::sdk::error::Result<::streamlib::sdk::pubsub::LoadedProjectIdentity> {
                $crate::control_plane_stub_support::refuse_a_project_the_stub_runtime_does_not_load(
                    project_id,
                )?;
                Ok($crate::control_plane_stub_support::the_stub_projects_loaded_identity())
            }
            fn live_performance_of_the_project_since(
                &self,
                project_id: &str,
                _last_sent: Option<::streamlib::sdk::runtime::LivePerformanceLastSent>,
            ) -> ::streamlib::sdk::error::Result<
                Option<(
                    ::streamlib_runtime_client_contract::local_api_wire_contract::LivePerformanceMeasuredOnTheWire,
                    ::streamlib::sdk::runtime::LivePerformanceLastSent,
                )>,
            >{
                $crate::control_plane_stub_support::refuse_a_project_the_stub_runtime_does_not_load(
                    project_id,
                )?;
                Ok(None)
            }
            fn pictures_finished_since(
                &self,
                project_id: &str,
                _node: ::uuid::Uuid,
                _last_sent: Option<::streamlib::sdk::runtime::FinishedPicturesLastSent>,
            ) -> ::streamlib::sdk::error::Result<
                Option<(
                    ::streamlib_runtime_client_contract::local_api_wire_contract::PicturesFinishedOnTheWire,
                    ::streamlib::sdk::runtime::FinishedPicturesLastSent,
                )>,
            >{
                $crate::control_plane_stub_support::refuse_a_project_the_stub_runtime_does_not_load(
                    project_id,
                )?;
                Ok(None)
            }
            fn past_hour_of_a_project(
                &self,
                project_id: &str,
                _nodes: &[::uuid::Uuid],
                _links: &[String],
            ) -> ::streamlib::sdk::error::Result<
                ::streamlib_runtime_client_contract::local_api_wire_contract::ReadPastHourToolResult,
            > {
                $crate::control_plane_stub_support::refuse_a_project_the_stub_runtime_does_not_load(
                    project_id,
                )?;
                Ok(::streamlib_runtime_client_contract::local_api_wire_contract::ReadPastHourToolResult {
                    points: Default::default(),
                    nodes: Vec::new(),
                    wires: Vec::new(),
                })
            }
            fn what_ran_in_the_tick(
                &self,
                project_id: &str,
                _tick: i64,
                _beat_epoch: u64,
            ) -> ::streamlib::sdk::error::Result<
                ::streamlib_runtime_client_contract::local_api_wire_contract::ReadProjectTickToolResult,
            > {
                $crate::control_plane_stub_support::refuse_a_project_the_stub_runtime_does_not_load(
                    project_id,
                )?;
                Ok(::streamlib_runtime_client_contract::local_api_wire_contract::ReadProjectTickToolResult {
                    nodes: Vec::new(),
                })
            }
            fn node_catalog_of_the_comp_a_call_names(
                &self,
                project_id: &str,
            ) -> ::streamlib::sdk::error::Result<
                Vec<::streamlib::sdk::descriptors::NodeDescriptor>,
            > {
                $crate::control_plane_stub_support::refuse_a_project_the_stub_runtime_does_not_load(
                    project_id,
                )?;
                Ok(::streamlib::sdk::nodes::NODE_REGISTRY.list_registered())
            }
            fn node_types_described_in_the_interpreter_of_the_project_a_call_names(
                &self,
                project_id: &str,
            ) -> ::streamlib::sdk::error::Result<
                Vec<::streamlib::sdk::descriptors::NodeDescriptor>,
            > {
                $crate::control_plane_stub_support::refuse_a_project_the_stub_runtime_does_not_load(
                    project_id,
                )?;
                Ok(Vec::new())
            }
            fn node_types_installed_modules_declare_in_the_comp_a_call_names(
                &self,
                project_id: &str,
            ) -> ::streamlib::sdk::error::Result<
                Vec<(
                    ::streamlib::sdk::descriptors::NodeDescriptor,
                    ::streamlib::sdk::nodes::InstalledModuleOfANodeType,
                )>,
            > {
                $crate::control_plane_stub_support::refuse_a_project_the_stub_runtime_does_not_load(
                    project_id,
                )?;
                Ok(Vec::new())
            }
            fn pin_conversions_of_the_comp_a_call_names(
                &self,
                project_id: &str,
            ) -> ::streamlib::sdk::error::Result<
                ::std::sync::Arc<[::streamlib::sdk::descriptors::PinConversion]>,
            > {
                $crate::control_plane_stub_support::refuse_a_project_the_stub_runtime_does_not_load(
                    project_id,
                )?;
                Ok(::streamlib::sdk::nodes::NODE_REGISTRY.pin_conversions())
            }
            fn run_a_graph_generator_in_the_interpreter_of_the_comp_a_call_names(
                &self,
                project_id: &str,
                generator: &str,
                _fragment_name: Option<&str>,
                _promoted_settings: &::serde_json::Map<String, ::serde_json::Value>,
            ) -> ::streamlib::sdk::error::Result<::serde_json::Value> {
                $crate::control_plane_stub_support::refuse_a_project_the_stub_runtime_does_not_load(
                    project_id,
                )?;
                Err(::streamlib::sdk::error::Error::Configuration(format!(
                    "graph generator `{generator}` did not run: the stub runtime's comp \
                     runs no interpreter"
                )))
            }
            fn ids_of_the_loaded_projects(&self) -> Vec<String> {
                vec![$crate::control_plane_stub_support::STUB_PROJECT_ID.to_string()]
            }
            fn open_project(
                &self,
                _request: ::streamlib::sdk::runtime::ProjectOpenOrReloadRequest,
            ) -> ::streamlib::sdk::error::Result<::streamlib::sdk::runtime::ProjectActionQueued> {
                Err($crate::control_plane_stub_support::the_stub_runtime_takes_no_project_action(
                    "open_project",
                ))
            }
            fn close_project(
                &self,
                _project_directory: &::std::path::Path,
            ) -> ::streamlib::sdk::error::Result<::streamlib::sdk::runtime::ProjectActionQueued> {
                Err($crate::control_plane_stub_support::the_stub_runtime_takes_no_project_action(
                    "close_project",
                ))
            }
            fn make_the_projects_venv_current(
                &self,
                _project_directory: &::std::path::Path,
            ) -> ::streamlib::sdk::error::Result<::streamlib::sdk::runtime::ProjectActionQueued> {
                Err($crate::control_plane_stub_support::the_stub_runtime_takes_no_project_action(
                    "make_the_projects_venv_current",
                ))
            }
            fn reload_project(
                &self,
                _request: ::streamlib::sdk::runtime::ProjectOpenOrReloadRequest,
            ) -> ::streamlib::sdk::error::Result<::streamlib::sdk::runtime::ProjectActionQueued> {
                Err($crate::control_plane_stub_support::the_stub_runtime_takes_no_project_action(
                    "reload_project",
                ))
            }
            fn create_project(
                &self,
                _request: ::streamlib::sdk::runtime::CreateProjectRequest,
            ) -> ::streamlib::sdk::error::Result<::streamlib::sdk::runtime::ProjectCreationQueued>
            {
                Err($crate::control_plane_stub_support::the_stub_runtime_takes_no_project_action(
                    "create_project",
                ))
            }
            fn list_samples(
                &self,
            ) -> ::streamlib_runtime_client_contract::local_api_wire_contract::ListSamplesToolResult
            {
                ::streamlib_runtime_client_contract::local_api_wire_contract::ListSamplesToolResult {
                    samples: ::std::vec::Vec::new(),
                }
            }
            fn describe_project_action(
                &self,
                _action_id: &str,
            ) -> ::streamlib::sdk::error::Result<::streamlib::sdk::runtime::ProjectLifecycleAction> {
                Err($crate::control_plane_stub_support::the_stub_runtime_takes_no_project_action(
                    "describe_project_action",
                ))
            }
            fn cancel_project_action(
                &self,
                _action_id: &str,
            ) -> ::streamlib::sdk::error::Result<::streamlib::sdk::runtime::ProjectLifecycleAction> {
                Err($crate::control_plane_stub_support::the_stub_runtime_takes_no_project_action(
                    "cancel_project_action",
                ))
            }
            fn project_actions_under_way(&self) -> Vec<::streamlib::sdk::runtime::ProjectLifecycleAction> {
                Vec::new()
            }
            fn listen_for_each_project_action_change(
                &self,
            ) -> ::tokio::sync::broadcast::Receiver<String> {
                ::tokio::sync::broadcast::channel(1).1
            }
            fn forget_the_comp_of_a_deleted_comp_asset(
                &self,
                _project: ::uuid::Uuid,
                _comp_asset: ::uuid::Uuid,
            ) -> ::streamlib::sdk::error::Result<Option<String>> {
                Err($crate::control_plane_stub_support::the_stub_runtime_takes_no_project_action(
                    "delete_asset",
                ))
            }
            fn remove_project(
                &self,
                _project_directory: &::std::path::Path,
            ) -> ::streamlib::sdk::error::Result<::streamlib::sdk::runtime::ProjectActionQueued> {
                Err($crate::control_plane_stub_support::the_stub_runtime_takes_no_project_action(
                    "remove_project",
                ))
            }
            fn delete_project(
                &self,
                _project_directory: &::std::path::Path,
            ) -> ::streamlib::sdk::error::Result<::streamlib::sdk::runtime::ProjectActionQueued> {
                Err($crate::control_plane_stub_support::the_stub_runtime_takes_no_project_action(
                    "delete_project",
                ))
            }
            fn show_the_comp_of_a_comp_asset_under(
                &self,
                _project: ::uuid::Uuid,
                _comp_asset: ::uuid::Uuid,
                _display_name: &str,
            ) -> Option<String> {
                None
            }
            fn load_the_comp_of_a_created_comp_asset(
                &self,
                _project_directory: &::std::path::Path,
                _comp_asset: ::uuid::Uuid,
            ) -> Option<::streamlib::sdk::runtime::ProjectActionQueued> {
                None
            }
            fn bring_the_projects_the_project_runs_as_its_own_in_line_with_what_it_places(
                &self,
                _project_directory: &::std::path::Path,
            ) -> Option<::streamlib::sdk::runtime::ProjectActionQueued> {
                None
            }
            fn the_project_is_open_once_its_queued_actions_run(
                &self,
                project_directory: &::std::path::Path,
            ) -> bool {
                project_directory
                    == ::std::path::Path::new(
                        $crate::control_plane_stub_support::STUB_PROJECT_DIRECTORY,
                    )
            }
            fn list_open_projects(&self) -> Vec<::streamlib::sdk::runtime::OpenProjectListing> {
                vec![::streamlib::sdk::runtime::OpenProjectListing {
                    project_id: $crate::control_plane_stub_support::STUB_PROJECT_ID.to_string(),
                    display_name: $crate::control_plane_stub_support::STUB_PROJECT_ID.to_string(),
                    project_location: Some(::streamlib::sdk::runtime::ProjectLocation {
                        project_directory: ::std::path::PathBuf::from(
                            $crate::control_plane_stub_support::STUB_PROJECT_DIRECTORY,
                        ),
                        project: $crate::control_plane_stub_support::STUB_PROJECT,
                        comp_asset: $crate::control_plane_stub_support::STUB_COMP_ASSET,
                    }),
                    state: ::streamlib::sdk::runtime::OpenProjectListingState::Running,
                    node_count: None,
                    failed_because: None,
                    condition: ::streamlib_runtime_client_contract::local_api_wire_contract::ProjectConditionOnTheWire::healthy(
                        ::streamlib_runtime_client_contract::local_api_wire_contract::ProjectLoadOnTheWire::Loaded,
                    ),
                    capture_devices_whose_access_was_never_asked_for: Vec::new(),
                    project_action_under_way: None,
                    project_time_held: false,
                }]
            }
            fn set_project_clock_scale(
                &self,
                _project_id: &str,
                _scale: f64,
            ) -> ::streamlib::sdk::error::Result<::streamlib::sdk::context::ProjectClockReading> {
                Err($crate::control_plane_stub_support::the_stub_runtime_takes_no_project_action(
                    "set_project_clock_scale",
                ))
            }
            fn set_project_time_held(
                &self,
                _project_id: &str,
                _held: bool,
            ) -> ::streamlib::sdk::error::Result<()> {
                Err($crate::control_plane_stub_support::the_stub_runtime_takes_no_project_action(
                    "set_project_time_held",
                ))
            }
            fn report_presentation(
                &self,
                _project_id: &str,
                _presenter: &str,
                _presentation: ::streamlib::sdk::context::PresentationReported,
            ) -> ::streamlib::sdk::error::Result<
                ::streamlib_runtime_client_contract::local_api_wire_contract::BeatAsAPresenterFindsIt,
            > {
                Err($crate::control_plane_stub_support::the_stub_runtime_takes_no_project_action(
                    "report_presentation",
                ))
            }
            fn start_recording(
                &self,
                _project_id: &str,
                _seconds: ::std::option::Option<u32>,
            ) -> ::streamlib::sdk::error::Result<
                ::streamlib_runtime_client_contract::local_api_wire_contract::StartRecordingToolResult,
            > {
                Err($crate::control_plane_stub_support::the_stub_runtime_takes_no_project_action(
                    "start_recording",
                ))
            }
            fn stop_recording(
                &self,
                _recording_id: &str,
            ) -> ::streamlib::sdk::error::Result<
                ::streamlib_runtime_client_contract::local_api_wire_contract::StopRecordingToolResult,
            > {
                Err($crate::control_plane_stub_support::the_stub_runtime_takes_no_project_action(
                    "stop_recording",
                ))
            }
            fn add_a_marker_to_the_recording(
                &self,
                _recording_id: &str,
                _name: &str,
                _author: &::streamlib_project_repository::ProjectTransactionAuthor,
            ) -> ::streamlib::sdk::error::Result<
                ::streamlib_runtime_client_contract::local_api_wire_contract::AddRecordingMarkerToolResult,
            > {
                Err($crate::control_plane_stub_support::the_stub_runtime_takes_no_project_action(
                    "add_a_marker_to_the_recording",
                ))
            }
            fn record_an_edit_of_the_project_in(
                &self,
                _project_directory: &::std::path::Path,
                _words: &str,
                _author: &::streamlib_project_repository::ProjectTransactionAuthor,
                _took_effect_at: ::std::time::Instant,
            ) {
            }
            fn saved_performance_recordings(
                &self,
            ) -> ::streamlib::sdk::error::Result<
                ::std::sync::Arc<::streamlib::sdk::runtime::SavedPerformanceRecordings>,
            > {
                Err($crate::control_plane_stub_support::the_stub_runtime_takes_no_project_action(
                    "saved_performance_recordings",
                ))
            }
            fn lock_the_python_requirements_of_the_project_in(
                &self,
                _project_directory: &::std::path::Path,
            ) -> ::std::result::Result<(), String> {
                Ok(())
            }
            fn the_core_nodes_project_directory_this_runtime_carries(
                &self,
            ) -> ::std::option::Option<::std::path::PathBuf> {
                None
            }
            fn the_core_project_history_directory(
                &self,
            ) -> ::std::option::Option<::std::path::PathBuf> {
                None
            }
            fn record_first_party_package_moves_in(
                &self,
                _history: ::std::sync::Arc<
                    dyn ::streamlib::sdk::runtime::ProjectHistoryRecordingFirstPartyPackageMoves,
                >,
            ) {
            }
            fn check_a_projects_extension_code(
                &self,
                project_directory: &::std::path::Path,
                paths: ::std::option::Option<&[String]>,
            ) -> ::streamlib::sdk::runtime::ExtensionCodeCheck {
                ::streamlib::sdk::runtime::ExtensionCodeCheckersHeld::default()
                    .check_a_projects_extension_code(project_directory, paths, None)
            }
            fn a_template_from_the_extension_sdk_kit(
                &self,
                project_directory: &::std::path::Path,
                template_file: &str,
            ) -> ::std::result::Result<::streamlib::sdk::runtime::ExtensionSdkKitTemplate, String> {
                ::streamlib::sdk::runtime::ExtensionCodeCheckersHeld::default()
                    .a_template_from_the_kit(project_directory, template_file, None)
            }
        }
    };
}

pub(crate) use a_stub_runtime_loading_this_stub_as_its_only_project;

mod graph_mutations_recorded_by_a_stub;
pub(crate) use graph_mutations_recorded_by_a_stub::{
    ArmedAddNodeRefusal, GraphEditsOfAStubAppliedOneByOne, graph_mutation_ops_record_the_call,
};

mod captured_tracing_targets;
pub(crate) use captured_tracing_targets::CapturedTracingTargets;

/// The real router over `operations_on_the_loaded_projects`, served on a
/// local API socket at `local_api_socket_path` until the returned server is
/// dropped.
pub(crate) fn serve_the_control_plane_router_at(
    operations_on_the_loaded_projects: ::std::sync::Arc<
        dyn ::streamlib::sdk::runtime::OperationsOnTheProjectsLoadedInThisRuntime,
    >,
    local_api_socket_path: &::std::path::Path,
) -> crate::local_api_socket::RunningLocalApiSocketServer {
    crate::local_api_socket::bind_local_api_socket(local_api_socket_path)
        .expect("the local API socket binds in a fresh directory")
        .serve_router(
            |local_api_stopping_token| {
                crate::handlers::build_router(
                    operations_on_the_loaded_projects,
                    local_api_stopping_token,
                )
                .local_api_socket_router
            },
            &::tokio::runtime::Handle::current(),
        )
        .expect("the bound local API socket is served")
}

/// The real router over a runtime's loaded projects, served on a local API
/// socket in a fresh temp directory for as long as this lives.
pub(crate) struct LocalApiServedOnAFreshSocket {
    pub(crate) local_api_socket_path: ::std::path::PathBuf,
    running_server: Option<crate::local_api_socket::RunningLocalApiSocketServer>,
    _socket_directory: ::tempfile::TempDir,
}

impl LocalApiServedOnAFreshSocket {
    /// Over `operations_on_the_loaded_projects`.
    pub(crate) fn over(
        operations_on_the_loaded_projects: ::std::sync::Arc<
            dyn ::streamlib::sdk::runtime::OperationsOnTheProjectsLoadedInThisRuntime,
        >,
    ) -> Self {
        // Owner-only by an explicit chmod: a plain temp directory made while
        // another test binds an iceoryx2 listener loses its search bit, and the
        // bind below is then refused with a permission error.
        let socket_directory =
            ::streamlib::sdk::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode()
                .expect("a temp directory");
        let local_api_socket_path = local_api_socket_path_of_the_test_in(socket_directory.path());
        Self {
            running_server: Some(serve_the_control_plane_router_at(
                operations_on_the_loaded_projects,
                &local_api_socket_path,
            )),
            local_api_socket_path,
            _socket_directory: socket_directory,
        }
    }

    /// Stop serving, as the node does when it stops.
    pub(crate) fn stop_serving(&mut self) {
        drop(self.running_server.take());
    }
}

mod local_api_test_client;
pub(crate) use local_api_test_client::{
    LocalApiTestClientReadHalf, LocalApiTestClientStream, LocalApiTestClientWriteHalf,
    connect_to_the_local_api_at, end_the_clients_input, local_api_socket_path_of_the_test_in,
};
mod requests_over_the_local_api_socket;
#[cfg(feature = "machine-directories-under-a-test-root")]
pub(crate) use requests_over_the_local_api_socket::http_post_over_the_local_api_socket;
pub(crate) use requests_over_the_local_api_socket::response_head_over_the_socket;
