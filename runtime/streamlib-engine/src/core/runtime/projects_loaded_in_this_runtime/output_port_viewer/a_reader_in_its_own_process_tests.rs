// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A viewer that is a process of its own, as Studio is one: with nothing but a hand-off it reads
//! the pixels of the frames a port carries, and lets each one go, at the port's rate.

use std::ffi::OsStr;
use std::io::{BufRead as _, BufReader};
use std::process::Child;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use serial_test::serial;
use streamlib_consumer_rhi::ConsumerVulkanDevice;
use streamlib_gpu_frame_import_client::{GpuPoolFrameHoldRefusal, GpuPoolFrameImporterOfAViewer};
use streamlib_ipc_types::{
    DataChannelPayloadDescriptor, GpuPoolSlotFrameDescriptorBody, GpuPoolSlotRehandTest,
    ImageFrameDescriptorBody, ImageFrameH273Color, OutputPortViewerReader,
};
use streamlib_runtime_client_contract::local_api_wire_contract::OutputPortViewerReads;
use streamlib_surface_client::ViewedFrameReadBy;

use super::OutputPortViewerChannelHandOff;
use super::tests::{ARunningCameraWithNoLinks, TheFramesOwnPoolSlot, the_next_message_read};
use crate::core::context::{GpuPoolClaimTableRowLease, GpuPoolClaimTablesOfOnePool};
use crate::core::rhi::{PixelBuffer, PixelFormat};
use crate::core::test_support::{
    path_of_the_test, start_this_test_in_a_child_process_with_environment,
};
use crate::iceoryx2::MessageGroupBoundary;
use crate::vulkan::rhi::{HostVulkanBuffer, HostVulkanDevice};

/// Set only in the child process the test re-runs itself in, to the hand-off it reads by.
const READER_PROCESS_HAND_OFF_ENVIRONMENT_VARIABLE: &str =
    "STREAMLIB_TEST_OUTPUT_PORT_READER_PROCESS_HAND_OFF";

/// What the reader process prints once it reads the port's channel.
const THE_READER_SUBSCRIBED: &str = "the reader subscribed";
/// What the reader process prints once it read a first frame.
const THE_READER_READ_A_FRAME: &str = "the reader read a frame";
/// What the reader process prints before the number of frames it read.
const FRAMES_READ: &str = "frames read: ";

/// How long the reader process has to say its next line.
const THE_READER_SAYS_IT_WITHIN: Duration = Duration::from_secs(30);

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 720;
const BYTE_SIZE: usize = (WIDTH * 4 * HEIGHT) as usize;
const POOL_SLOTS: usize = 4;
const FRAMES_AT_THE_PORTS_RATE: u8 = 120;
const TIME_BETWEEN_FRAMES: Duration = Duration::from_micros(16_667);

/// One slot of the port's pool.
struct PoolSlotOfThePort {
    key: String,
    exported: Arc<HostVulkanBuffer>,
    row_lease: GpuPoolClaimTableRowLease,
    /// The generation of the frame last written, 0 before the first.
    generation: u64,
}

impl PoolSlotOfThePort {
    /// Whether no reader holds the slot's last frame, nor can claim it any more.
    fn is_retired_for_another_frame(&self) -> bool {
        self.generation == 0
            || self.row_lease.row().retire_for_a_rehand(self.generation)
                == GpuPoolSlotRehandTest::RetiredForTheRehand
    }
}

/// A frame's number is every byte of its pixels and its message's timestamp.
#[test]
#[serial]
fn a_reader_in_its_own_process_reads_a_ports_pixels_at_the_ports_rate() {
    if let Ok(hand_off) = std::env::var(READER_PROCESS_HAND_OFF_ENVIRONMENT_VARIABLE) {
        read_every_frame_the_hand_off_leads_to(&hand_off);
        return;
    }

    let host_device = match HostVulkanDevice::new() {
        Ok(host_device) => host_device,
        Err(unavailable) => {
            println!("skipping: no host Vulkan device ({unavailable})");
            return;
        }
    };
    if crate::core::test_support::skipped_for_want_of_memory_export_by(&host_device) {
        return;
    }
    let camera = ARunningCameraWithNoLinks::load();
    let engine_resources = Arc::clone(camera.project.engine_resources_shared_by_every_project());
    engine_resources.reach_the_engine_gpu(Arc::new(TheFramesOwnPoolSlot));
    let engine_surface_store = engine_resources
        .a_connected_surface_store_owned_by("engine:a-port-read-elsewhere".to_string())
        .expect("the engine's surface store connects");
    let leases = &engine_resources.surface_check_out_leases;
    let mut claim_tables_of_the_pool =
        GpuPoolClaimTablesOfOnePool::named("a-pool-read-in-another-process");
    let mut pool_slots: Vec<PoolSlotOfThePort> = (0..POOL_SLOTS)
        .map(|slot_index| {
            let key = format!("a-slot-read-in-another-process-{slot_index}");
            let exported = Arc::new(
                HostVulkanBuffer::new_exported_as_an_opaque_handle_host_cached(
                    &host_device,
                    BYTE_SIZE as u64,
                )
                .expect("a device exporting memory exports a buffer"),
            );
            let pixel_buffer = PixelBuffer::from_host_vulkan_buffer(
                Arc::clone(&exported),
                WIDTH,
                HEIGHT,
                4,
                PixelFormat::Bgra32,
            );
            engine_surface_store
                .register_buffer(&key, &pixel_buffer)
                .expect("the engine registers the pool slot");
            let row_lease = claim_tables_of_the_pool
                .lease_a_row_for_a_slot(leases.gpu_pool_claim_tables(), &key)
                .expect("the pool leases its slot a row");
            PoolSlotOfThePort {
                key,
                exported,
                row_lease,
                generation: 0,
            }
        })
        .collect();
    let mut write_the_frame = |frame_number: u8| {
        let longest_unwritten = pool_slots
            .iter()
            .position(PoolSlotOfThePort::is_retired_for_another_frame)
            .expect("the reader lets go of the frames it read");
        pool_slots[longest_unwritten..].rotate_left(1);
        let slot = pool_slots.last_mut().expect("the pool holds slots");
        // SAFETY: the export is a live mapping of BYTE_SIZE bytes, and its slot is retired, so no
        // reader reads it.
        unsafe { std::ptr::write_bytes(slot.exported.mapped_ptr(), frame_number, BYTE_SIZE) };
        slot.generation += 1;
        slot.row_lease.row().publish_generation(slot.generation);
        leases
            .publish_frame_generation(&slot.key, slot.generation)
            .expect("the lease table takes the frame");
        camera
            .camera_output
            .write_bytes_described_by(
                "out1",
                &[],
                i64::from(frame_number),
                MessageGroupBoundary::StartsGroup,
                DataChannelPayloadDescriptor::image_frame(ImageFrameDescriptorBody {
                    slot: GpuPoolSlotFrameDescriptorBody {
                        pool: slot.row_lease.table().pool_uuid(),
                        slot: slot.row_lease.row_index(),
                        generation: slot.generation,
                        timeline_value: 0,
                        image_layout: 0,
                    },
                    width: WIDTH,
                    height: HEIGHT,
                    format: 0,
                    color: ImageFrameH273Color::UNSPECIFIED,
                    color_space: 0,
                }),
            )
            .expect("the camera writes the frame");
    };

    let viewer = camera.open_a_viewer("out1").expect("the viewer opens");
    let reader_process = ReaderProcess::started_with(viewer.hand_off());
    reader_process.what_follows_once_it_says(THE_READER_SUBSCRIBED);
    write_the_frame(0);
    reader_process.what_follows_once_it_says(THE_READER_READ_A_FRAME);
    let began = Instant::now();
    for frame_number in 1..=FRAMES_AT_THE_PORTS_RATE {
        write_the_frame(frame_number);
        let next_at = began + TIME_BETWEEN_FRAMES * u32::from(frame_number);
        std::thread::sleep(next_at.saturating_duration_since(Instant::now()));
    }
    let frames_read: u32 = reader_process
        .what_follows_once_it_says(FRAMES_READ)
        .parse()
        .expect("the reader says a number of frames");
    reader_process.ends_having_passed();

    println!("read {frames_read} of {FRAMES_AT_THE_PORTS_RATE} frames written at 60 a second");
    assert!(
        frames_read >= u32::from(FRAMES_AT_THE_PORTS_RATE) * 9 / 10,
        "the reader read {frames_read} of {FRAMES_AT_THE_PORTS_RATE} frames"
    );
    assert!(
        pool_slots
            .iter()
            .all(|slot| !slot.row_lease.row().is_claimed()),
        "the reader let every frame go"
    );
}

/// The reader process: every frame's pixels, up to the last frame.
fn read_every_frame_the_hand_off_leads_to(hand_off: &str) {
    let hand_off: serde_json::Value = serde_json::from_str(hand_off).expect("the hand-off");
    let stated = |field: &str| hand_off[field].as_str().expect("the hand-off states it");
    let mut reader = OutputPortViewerReader::subscribe(
        std::path::Path::new(stated("iceoryx2_domain_root")),
        stated("channel_service_name"),
        stated("wake_service_name"),
        "a-reader-in-its-own-process",
        OutputPortViewerReads::LatestMessage,
    )
    .expect("the reader subscribes to the port's channel");
    let importer = GpuPoolFrameImporterOfAViewer::new(
        stated("surface_share_address"),
        ViewedFrameReadBy::CpuRead,
    );
    println!("\n{THE_READER_SUBSCRIBED}");

    let mut device: Option<Arc<ConsumerVulkanDevice>> = None;
    let mut frames_read = 0;
    let mut pixels_expected = vec![0u8; BYTE_SIZE];
    loop {
        let message = the_next_message_read(&mut reader);
        let frame =
            ImageFrameDescriptorBody::from_descriptor_body(&message.payload_descriptor.body);
        let held = match importer.hold_the_frame(frame.slot) {
            Ok(held) => held,
            Err(GpuPoolFrameHoldRefusal::Recycled { .. }) => continue,
            Err(refusal) => panic!("the reader could not hold a frame: {refusal:?}"),
        };
        let pool_slot = held.pool_slot();
        let device = device.get_or_insert_with(|| {
            let the_runtimes_graphics_card = pool_slot
                .opaque_handle_exporting_device_uuid()
                .expect("a CPU read's memory names the runtime's graphics card");
            Arc::new(
                ConsumerVulkanDevice::new_on_the_device_the_runtime_named(
                    the_runtimes_graphics_card,
                )
                .expect("the reader opens the runtime's graphics card"),
            )
        });
        let pixels = pool_slot
            .bytes_for_a_cpu_read(device)
            .expect("the reader reads the frame's memory");
        pixels_expected
            .fill(u8::try_from(message.timestamp_ns).expect("the camera numbers its frames"));
        assert!(
            pixels == pixels_expected,
            "frame {} holds other pixels",
            message.timestamp_ns
        );
        drop(held);
        if message.timestamp_ns == 0 {
            println!("{THE_READER_READ_A_FRAME}");
            continue;
        }
        frames_read += 1;
        if message.timestamp_ns == i64::from(FRAMES_AT_THE_PORTS_RATE) {
            println!("{FRAMES_READ}{frames_read}");
            return;
        }
    }
}

/// This test binary re-run as the reader, ended with this.
struct ReaderProcess {
    child: Child,
    /// Each line the reader says, until it closes its output.
    says: mpsc::Receiver<String>,
}

impl ReaderProcess {
    fn started_with(hand_off: &OutputPortViewerChannelHandOff) -> Self {
        let hand_off = serde_json::json!({
            "iceoryx2_domain_root": hand_off.iceoryx2_domain_root,
            "channel_service_name": hand_off.channel_service_name,
            "wake_service_name": hand_off.wake_service_name,
            "surface_share_address": hand_off.surface_share_address,
        })
        .to_string();
        let mut child = start_this_test_in_a_child_process_with_environment(
            &path_of_the_test(
                module_path!(),
                "a_reader_in_its_own_process_reads_a_ports_pixels_at_the_ports_rate",
            ),
            &[(
                READER_PROCESS_HAND_OFF_ENVIRONMENT_VARIABLE,
                OsStr::new(&hand_off),
            )],
        );
        let output = BufReader::new(child.stdout.take().expect("the reader's piped output"));
        let (said, says) = mpsc::channel();
        // Reads to the end whether or not anyone listens: a reader that cannot write fails.
        std::thread::spawn(move || {
            for line in output.lines().map_while(std::result::Result::ok) {
                let _ = said.send(line);
            }
        });
        Self { child, says }
    }

    /// The rest of the reader's next line that starts with `line_start`.
    fn what_follows_once_it_says(&self, line_start: &str) -> String {
        loop {
            let line = self
                .says
                .recv_timeout(THE_READER_SAYS_IT_WITHIN)
                .unwrap_or_else(|ended| panic!("the reader never said {line_start:?}: {ended}"));
            if let Some(rest) = line.strip_prefix(line_start) {
                return rest.to_owned();
            }
        }
    }

    fn ends_having_passed(mut self) {
        while self.says.recv_timeout(THE_READER_SAYS_IT_WITHIN).is_ok() {}
        assert!(self.child.wait().expect("the reader ends").success());
    }
}

impl Drop for ReaderProcess {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
