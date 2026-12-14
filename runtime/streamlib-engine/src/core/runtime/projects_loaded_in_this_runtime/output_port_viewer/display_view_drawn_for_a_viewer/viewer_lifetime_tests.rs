// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A viewer opened through a display view on the real-project viewer harness: the display view is
//! in the project while the viewer stays open and out of it once the viewer drops, and neither
//! `graph` nor a reconcile ever sees it; a refused open leaves none.

use std::collections::BTreeMap;
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};

use serial_test::serial;
use streamlib_ipc_types::OutputPortViewerReader;
use streamlib_runtime_client_contract::local_api_wire_contract::DisplayInAnOcio;

use super::super::tests::{ARunningCameraWithNoLinks, the_next_message_read};
use super::*;
use crate::core::descriptors::{
    NodeClassShortName, NodeDescriptor, PinDeclaration, PortDescriptor,
};
use crate::core::graph::NodeInstanceWithItsOutOfProcessLinkWiring;
use crate::core::nodes::{NODE_REGISTRY, NodeInstance};
use crate::iceoryx2::OutputWriterInner;

/// How long a display view's removal, made off the thread that drops its viewer, may take.
const TAKEN_OUT_WITHIN: Duration = Duration::from_secs(5);

/// How long an open viewer is watched for its display view leaving too soon.
const WATCHED_WHILE_OPEN: Duration = Duration::from_millis(300);

#[crate::node(execution = manual, output("out1", pin_type = Texture, formats = ["rgba8_unorm"]))]
pub(crate) fn texture_camera_for_a_display_view() {}

#[crate::node(
    execution = manual,
    input("picture", pin_type = Texture),
    output("displayed", pin_type = Texture, formats = ["rgba8_unorm"]),
)]
pub(crate) fn display_view_stand_in() {}

fn register_the_stand_ins() {
    static REGISTER: Once = Once::new();
    REGISTER.call_once(|| {
        NODE_REGISTRY.register::<TextureCameraForADisplayView::Node>();
    });
}

fn a_texture() -> PinType {
    PinType::Texture {
        pixel_formats: Vec::new(),
    }
}

/// A running project whose `camera` writes Textures on `out1`, resolving the display view's type
/// as one that runs no node of its own, so the test runs its stand-in in its place.
fn a_texture_camera() -> ARunningCameraWithNoLinks {
    register_the_stand_ins();
    let camera = ARunningCameraWithNoLinks::load_running::<TextureCameraForADisplayView::Node>(
        TextureCameraForADisplayView::node_class_import_path(),
    );
    resolve_the_display_view_type_in(&camera);
    camera
}

fn resolve_the_display_view_type_in(camera: &ARunningCameraWithNoLinks) {
    camera
        .project
        .node_types_this_project_resolves()
        .register_a_described_type_that_runs_no_node_for_a_test(
            NodeDescriptor::new(
                NodeClassShortName::new("DisplayViewOfAViewer").unwrap(),
                NodeClassImportPath::new(DISPLAY_VIEW_OF_A_VIEWER_NODE_TYPE).unwrap(),
                "a viewer's display view, for a test",
            )
            .with_input(PortDescriptor::new(
                DISPLAY_VIEW_OF_A_VIEWER_PICTURE_INPUT,
                "",
                true,
                PinDeclaration::exactly(a_texture()),
            ))
            .with_output(PortDescriptor::new(
                DISPLAY_VIEW_OF_A_VIEWER_DISPLAYED_OUTPUT,
                "",
                false,
                PinDeclaration::exactly(a_texture()),
            )),
            None,
        )
        .unwrap();
}

fn the_studio_config_listed() -> ListColorSpacesToolResult {
    ListColorSpacesToolResult {
        ocio: "ocio://studio-config".to_string(),
        default_display: "sRGB - Display".to_string(),
        default_view: "ACES 2.0 - SDR 100 nits (Rec.709)".to_string(),
        color_spaces: Vec::new(),
        displays: vec![DisplayInAnOcio {
            name: "sRGB - Display".to_string(),
            views: vec!["ACES 2.0 - SDR 100 nits (Rec.709)".to_string()],
            color_space_of_each_view: BTreeMap::from([(
                "ACES 2.0 - SDR 100 nits (Rec.709)".to_string(),
                "sRGB - Display".to_string(),
            )]),
        }],
        looks: Vec::new(),
    }
}

fn asked(display: &str, view: &str) -> DisplayViewAViewerAsksFor {
    DisplayViewAViewerAsksFor {
        display: display.to_string(),
        view: view.to_string(),
    }
}

fn the_aces_view() -> DisplayViewAViewerAsksFor {
    asked("sRGB - Display", "ACES 2.0 - SDR 100 nits (Rec.709)")
}

/// The display view's node of `camera`'s project, as the compiler's graph holds it: its id and
/// whether it stands, the first one any stands.
fn the_display_view_in(camera: &ARunningCameraWithNoLinks) -> Option<(NodeRunId, bool)> {
    camera.project.compiler.scope_reading(|graph| {
        let mut display_views: Vec<(NodeRunId, bool)> = graph
            .traversal()
            .v(())
            .iter()
            .filter(|node| node.node_type.as_str() == DISPLAY_VIEW_OF_A_VIEWER_NODE_TYPE)
            .map(|node| (node.id.clone(), node.stands()))
            .collect();
        display_views.sort_by_key(|(_, stands)| !*stands);
        display_views.into_iter().next()
    })
}

/// Whether a standing link runs from `camera`'s `out1` into `display_view`'s picture.
fn a_standing_link_runs_into(camera: &ARunningCameraWithNoLinks, display_view: &NodeRunId) -> bool {
    camera.project.compiler.scope_reading(|graph| {
        graph.traversal().e(()).iter().any(|link| {
            link.source().node_run_id() == &camera.camera_id
                && link.source().port_name() == "out1"
                && link.to_port().node_run_id() == display_view
                && link.to_port().port_name() == DISPLAY_VIEW_OF_A_VIEWER_PICTURE_INPUT
                && graph.stands(link)
        })
    })
}

/// Run the stand-in in place of the display view an open adds to `camera`'s project, once it is
/// there, as its helper process would; its output writer, to write as the display view does.
fn run_the_stand_in_once_the_open_adds_it(
    camera: &ARunningCameraWithNoLinks,
) -> std::thread::JoinHandle<Arc<OutputWriterInner>> {
    let compiler = Arc::clone(&camera.project.compiler);
    std::thread::spawn(move || {
        let gave_up_at = Instant::now() + TAKEN_OUT_WITHIN;
        loop {
            let display_view = compiler.scope_reading(|graph| {
                graph
                    .traversal()
                    .v(())
                    .iter()
                    .find(|node| node.node_type.as_str() == DISPLAY_VIEW_OF_A_VIEWER_NODE_TYPE)
                    .map(|node| node.id.clone())
            });
            if let Some(display_view) = display_view {
                let mut instance = NodeInstance::new(Box::new(
                    <DisplayViewStandIn::Node as crate::core::GeneratedNode>::from_config(
                        Default::default(),
                    )
                    .expect("the stand-in constructs"),
                ));
                instance
                    .install_iceoryx2_resources()
                    .expect("the stand-in takes its iceoryx2 resources");
                let output = instance
                    .iceoryx2_output_writer_inner()
                    .expect("the stand-in holds an output writer");
                compiler.scope(|graph, _tx| {
                    let node = graph
                        .traversal_mut()
                        .v(&display_view)
                        .first_mut()
                        .expect("the display view is in the project");
                    NodeInstanceWithItsOutOfProcessLinkWiring::from(instance).attach_to(node);
                });
                return output;
            }
            assert!(
                Instant::now() < gave_up_at,
                "the open added no display view"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    })
}

fn open_through(
    camera: &ARunningCameraWithNoLinks,
    port: &str,
    display_view: DisplayViewAViewerAsksFor,
) -> Result<OutputPortViewerHeldOpen> {
    camera.async_runtime.block_on(
        camera
            .project
            .open_a_viewer_through_a_display_view_listed_by(
                &camera.camera_node_uuid,
                port,
                None,
                display_view,
                async { Ok(the_studio_config_listed()) },
            ),
    )
}

/// What `graph` and a reconcile read of `camera`'s project: the graph's nodes and links as it
/// renders them, and the live nodes and links a reconcile compares to the document.
fn what_graph_and_a_reconcile_read(
    camera: &ARunningCameraWithNoLinks,
) -> (serde_json::Value, serde_json::Value, Vec<Uuid>, usize) {
    let rendered = camera.project.to_json().unwrap();
    let mut live_nodes: Vec<Uuid> = camera
        .project
        .the_live_nodes()
        .into_iter()
        .map(|node| node.node_uuid)
        .collect();
    live_nodes.sort_unstable();
    (
        rendered["nodes"].clone(),
        rendered["links"].clone(),
        live_nodes,
        camera.project.the_live_links_by_node_uuid().len(),
    )
}

/// While a viewer through a display view stays open, its display view stands in the project,
/// linked from the viewed port, and `graph` and a reconcile read the project as before; once the
/// viewer drops, the display view and its link leave the project.
///
/// Mental-revert: with the guard's Drop doing nothing the display view outlives its viewer; with
/// the guard not stored on the viewer it leaves the project while the viewer is still open.
#[test]
#[serial]
fn a_display_view_stands_while_its_viewer_is_open_and_leaves_once_it_drops() {
    let camera = a_texture_camera();
    let read_before = what_graph_and_a_reconcile_read(&camera);
    let stand_in = run_the_stand_in_once_the_open_adds_it(&camera);

    let viewer = open_through(&camera, "out1", the_aces_view())
        .expect("a Texture port opens a viewer through a display view");
    stand_in.join().unwrap();
    let hand_off = viewer.hand_off().clone();
    assert_eq!(
        (
            hand_off.node_id.as_str(),
            hand_off.port.as_str(),
            hand_off.node_name.as_str()
        ),
        (camera.camera_node_uuid.as_str(), "out1", "camera"),
        "the answer names the port the viewer named"
    );
    assert_eq!(
        hand_off
            .display_view
            .as_ref()
            .map(|display_view| display_view.color_space.as_str()),
        Some("sRGB - Display")
    );

    std::thread::sleep(WATCHED_WHILE_OPEN);
    let (display_view, stands) =
        the_display_view_in(&camera).expect("the display view is in the project");
    assert!(stands, "the display view stands while its viewer is open");
    let name = camera.project.compiler.scope_reading(|graph| {
        graph
            .traversal()
            .v(&display_view)
            .first()
            .map(|node| node.display_name.clone())
    });
    assert!(
        name.as_deref()
            .is_some_and(|name| name.starts_with(DISPLAY_VIEW_NAME_PREFIX)
                && name.len() == DISPLAY_VIEW_NAME_PREFIX.len() + 32),
        "the display view takes a name no node of the project is given: {name:?}"
    );
    assert!(
        a_standing_link_runs_into(&camera, &display_view),
        "the viewed port links into the display view"
    );
    assert_eq!(
        what_graph_and_a_reconcile_read(&camera),
        read_before,
        "graph and a reconcile read the comp as they did before the viewer opened"
    );

    drop(viewer);
    let gave_up_at = Instant::now() + TAKEN_OUT_WITHIN;
    while the_display_view_in(&camera).is_some_and(|(_, stands)| stands) {
        assert!(
            Instant::now() < gave_up_at,
            "the display view outlived its viewer"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        !a_standing_link_runs_into(&camera, &display_view),
        "the display view's link left the project with it"
    );
    assert_eq!(what_graph_and_a_reconcile_read(&camera), read_before);
}

/// A frame the display view hands on as it read it, naming the camera's pooled slot, reaches
/// the viewer, which holds the slot through the surface-sharing socket while it reads it.
#[cfg(target_os = "linux")]
#[test]
#[serial]
fn a_frame_the_display_view_hands_on_unchanged_reaches_its_viewer_holding_its_pool_slot() {
    use streamlib_gpu_frame_import_client::GpuPoolFrameImporterOfAViewer;
    use streamlib_ipc_types::{
        DataChannelPayloadDescriptor, GpuPoolSlotFrameDescriptorBody, ImageFrameDescriptorBody,
        ImageFrameH273Color,
    };

    use crate::core::context::GpuPoolClaimTablesOfOnePool;
    use crate::core::rhi::{PixelBuffer, PixelFormat};
    use crate::iceoryx2::MessageGroupBoundary;
    use crate::vulkan::rhi::{HostVulkanBuffer, HostVulkanDevice};

    const WIDTH: u32 = 32;
    const HEIGHT: u32 = 8;
    const POOL_SLOT_KEY: &str = "a-forwarded-pool-slot";

    let host_device = match HostVulkanDevice::new() {
        Ok(host_device) => host_device,
        Err(unavailable) => {
            tracing::warn!("skipping: no host Vulkan device ({unavailable})");
            return;
        }
    };
    let exported =
        match HostVulkanBuffer::new_opaque_fd_export(&host_device, u64::from(WIDTH * 4 * HEIGHT)) {
            Ok(exported) => exported,
            Err(unavailable) => {
                tracing::warn!(
                    "skipping: no OPAQUE_FD buffer export on this device ({unavailable})"
                );
                return;
            }
        };
    let pool_slot = PixelBuffer::from_host_vulkan_buffer(
        Arc::new(exported),
        WIDTH,
        HEIGHT,
        4,
        PixelFormat::Bgra32,
    );

    struct TheFramesOwnPoolSlot;
    impl crate::linux::surface_share::EngineGpuOfTheSurfaces for TheFramesOwnPoolSlot {
        fn wait_for_every_write_submitted_to_the_surface(
            &self,
            _surface_id: &str,
        ) -> crate::core::error::Result<Option<streamlib_consumer_rhi::VulkanLayout>> {
            Ok(None)
        }

        fn surface_share_id_a_viewer_reads_the_frame_through(
            &self,
            frame_id: &str,
            _read_by: streamlib_surface_client::ViewedFrameReadBy,
            _layout_the_producer_left_the_frame_in: Option<streamlib_consumer_rhi::VulkanLayout>,
        ) -> crate::core::error::Result<String> {
            Ok(crate::core::rhi::pool_slot_key_of_surface_id(frame_id).to_string())
        }
    }

    let camera = a_texture_camera();
    let engine_resources = Arc::clone(camera.project.engine_resources_shared_by_every_project());
    engine_resources.reach_the_engine_gpu(Arc::new(TheFramesOwnPoolSlot));
    engine_resources
        .a_connected_surface_store_owned_by("engine:a-forwarded-pool".to_string())
        .expect("the engine's surface store connects")
        .register_buffer(POOL_SLOT_KEY, &pool_slot)
        .expect("the engine registers the pool slot");
    let mut claim_tables_of_the_pool = GpuPoolClaimTablesOfOnePool::named("a-forwarded-pool");
    let row_lease = claim_tables_of_the_pool
        .lease_a_row_for_a_slot(
            engine_resources
                .surface_check_out_leases
                .gpu_pool_claim_tables(),
            POOL_SLOT_KEY,
        )
        .expect("the pool leases its slot a row");
    row_lease.row().publish_generation(1);
    engine_resources
        .surface_check_out_leases
        .publish_frame_generation(POOL_SLOT_KEY, 1)
        .expect("the lease table takes the frame");

    let stand_in = run_the_stand_in_once_the_open_adds_it(&camera);
    let viewer = open_through(&camera, "out1", the_aces_view()).expect("the viewer opens");
    let display_view_output = stand_in.join().unwrap();
    let hand_off = viewer.hand_off().clone();
    let mut reader = OutputPortViewerReader::subscribe(
        &hand_off.iceoryx2_domain_root,
        &hand_off.channel_service_name,
        &hand_off.wake_service_name,
        "a-viewer-through-a-display-view",
        hand_off.viewer_reads,
    )
    .expect("the viewer subscribes to the display view's output");
    let frame_as_read = ImageFrameDescriptorBody {
        slot: GpuPoolSlotFrameDescriptorBody {
            pool: row_lease.table().pool_uuid(),
            slot: row_lease.row_index(),
            generation: 1,
            timeline_value: 0,
            image_layout: 0,
        },
        width: WIDTH,
        height: HEIGHT,
        format: 0,
        color: ImageFrameH273Color::UNSPECIFIED,
        color_space: 0,
    };
    display_view_output
        .write_bytes_described_by(
            DISPLAY_VIEW_OF_A_VIEWER_DISPLAYED_OUTPUT,
            &[],
            1,
            MessageGroupBoundary::StartsGroup,
            DataChannelPayloadDescriptor::image_frame(frame_as_read),
        )
        .expect("the display view hands the frame on as it read it");

    let message = the_next_message_read(&mut reader);
    let frame = ImageFrameDescriptorBody::from_descriptor_body(&message.payload_descriptor.body);
    assert_eq!(
        frame, frame_as_read,
        "the frame reaches the viewer unchanged"
    );
    let held = GpuPoolFrameImporterOfAViewer::new(
        hand_off
            .surface_share_address
            .clone()
            .expect("Linux hands every viewer the surface-sharing socket"),
        streamlib_surface_client::ViewedFrameReadBy::CpuRead,
    )
    .hold_the_frame(frame.slot)
    .expect("the viewer holds the pooled slot the frame names");
    assert!(
        row_lease.row().is_claimed(),
        "the slot stays leased while the viewer holds it"
    );
    drop(held);
    assert!(!row_lease.row().is_claimed());
    drop(reader);
    drop(viewer);
}

/// Whether `camera`'s project holds a display view, standing or not.
fn holds_a_display_view(camera: &ARunningCameraWithNoLinks) -> bool {
    the_display_view_in(camera).is_some()
}

/// A display view of a port carrying no Texture is refused before anything is added.
#[test]
#[serial]
fn a_display_view_of_a_port_carrying_no_texture_is_refused_leaving_none() {
    let camera = ARunningCameraWithNoLinks::load();
    resolve_the_display_view_type_in(&camera);

    let words = open_through(&camera, "out1", the_aces_view())
        .unwrap_err()
        .to_string();

    assert!(words.contains("a display view draws a Texture"), "{words}");
    assert!(!holds_a_display_view(&camera));
}

/// A display or view the config does not hold is refused before anything is added.
#[test]
#[serial]
fn a_display_view_the_config_does_not_hold_is_refused_leaving_none() {
    let camera = a_texture_camera();

    let no_display = open_through(&camera, "out1", asked("P3 - Display", "Raw"))
        .unwrap_err()
        .to_string();
    let no_view = open_through(&camera, "out1", asked("sRGB - Display", "Filmic"))
        .unwrap_err()
        .to_string();

    assert!(
        no_display.contains("has no display \"P3 - Display\""),
        "{no_display}"
    );
    assert!(no_view.contains("has no view \"Filmic\""), "{no_view}");
    assert!(!holds_a_display_view(&camera));
}

/// A display view whose type the comp cannot describe is refused before its add places a node,
/// so no failed display view stays in the project unseen.
#[test]
#[serial]
fn a_display_view_whose_type_nothing_resolves_is_refused_leaving_none() {
    register_the_stand_ins();
    let camera = ARunningCameraWithNoLinks::load_running::<TextureCameraForADisplayView::Node>(
        TextureCameraForADisplayView::node_class_import_path(),
    );

    let refused = open_through(&camera, "out1", the_aces_view()).unwrap_err();
    assert!(
        matches!(refused, Error::NodeTypesNotDescribed { .. }),
        "{refused:?}"
    );
    assert!(!holds_a_display_view(&camera));
}
