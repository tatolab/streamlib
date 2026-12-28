// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Per-runtime surface-sharing service.
//!
//! Each `Runner` owns one, listening where [`streamlib_surface_client::connect_to_surface_share`]
//! connects. A surface carries up to [`streamlib_surface_client::MAX_DMA_BUF_PLANES`] memory
//! handles, one for each plane of a multi-plane DMA-BUF.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use streamlib_surface_client::{
    AcceptedSurfaceShareConnection, GpuPoolClaimTableRowLeasedToASlot, MAX_DMA_BUF_PLANES,
    OwnedSurfaceShareHandle, SURFACE_SHARE_CLAIM_TABLE_OF_GPU_POOL_OP,
    SURFACE_SHARE_CLAIMANT_COLUMN_FIELD, SURFACE_SHARE_FRAME_IMAGE_LAYOUT_FIELD,
    SURFACE_SHARE_GPU_POOL_FIELD, SURFACE_SHARE_HOLDS_POOL_SLOT_IMPORT_FIELD,
    SURFACE_SHARE_IMPORT_POOL_SLOT_OP, SURFACE_SHARE_IMPORT_VIEWED_FRAME_OP,
    SURFACE_SHARE_POOL_SLOTS_FIELD, SURFACE_SHARE_RETIRED_POOL_SLOTS_FIELD,
    SURFACE_SHARE_THE_PROCESS_ASKING_ACQUIRED_IT_TO_WRITE_FIELD,
    SURFACE_SHARE_VIEWED_FRAME_IMPORTS_HELD_FIELD, SURFACE_SHARE_VIEWED_FRAME_READ_BY_FIELD,
    SurfaceShareListener, ViewedFrameReadBy, gpu_pool_uuid_wire_name,
    split_pool_slot_and_frame_generation,
};

use super::gpu_pool_claimant_process::GpuPoolClaimantProcess;
use crate::core::bytes_read_from_a_helper_process::BytesReadFromAHelperProcess;
use crate::core::context::surfaces_and_their_stores::surface_share_wire_verbs::{
    RefusalOfACheckOutThatWaitedForItsWrites, SURFACE_WIRE_FIELD_EXPORTING_DEVICE_UUID,
    SURFACE_WIRE_FIELD_VK_MEMORY_TYPE_INDEX, answer_release_check_out, answer_unregister,
    echo_the_tensor_layout_onto_a_lookup_reply, latch_the_first_named_runtime_id,
    parse_vk_image_create_info_fields, pixel_planes_of_a_pixel_buffer_registration,
    record_check_out_lease_or_refusal, refusal_of_a_retired_frame_id,
    release_what_a_closed_connection_held, requested_runtime_id, requested_surface_id,
    stated_vk_memory_type_index, tensor_layout_of_a_storage_buffer_registration,
    the_gpu_pool_claim_table_a_request_names,
};
use crate::core::context::{GpuPoolClaimantProcessId, SurfaceCheckOutLeaseHolderId};

use super::state::{
    SurfaceCheckOutOfARegistrationRefusal, SurfaceHandleInTheTable, SurfacePlaneCheckout,
    SurfaceRegistration, SurfaceShareState,
};
#[cfg(all(test, target_os = "linux"))]
use crate::core::context::surfaces_and_their_stores::surface_share_wire_verbs::{
    VK_IMAGE_ALLOCATION_SIZE_DEFAULT, VK_IMAGE_ARRAY_LAYERS_DEFAULT, VK_IMAGE_MIP_LEVELS_DEFAULT,
    VK_IMAGE_SAMPLES_DEFAULT, VK_IMAGE_TILING_DEFAULT, VK_IMAGE_TYPE_DEFAULT,
    VK_IMAGE_USAGE_DEFAULT,
};
#[cfg(target_os = "linux")]
use streamlib_runtime_client_contract::owner_only_directory::create_an_owner_only_directory_and_its_missing_parents;

#[cfg(target_os = "windows")]
mod a_produce_done_handle_that_only_waits;
#[cfg(test)]
mod a_surface_shared_over_the_connection_tests;
mod request_handlers;

use request_handlers::{
    PoolSlotKeysHandedMemoryOnThisConnection, handle_check_in, handle_check_out,
    handle_claim_table_of_gpu_pool, handle_import_pool_slot, handle_import_viewed_frame,
    handle_lookup, handle_register, handle_release_check_out, handle_unregister,
    handle_update_layout,
};
#[cfg(all(test, target_os = "linux"))]
mod tests;

/// The service, listening from [`Self::start`] until [`Self::stop`].
pub struct SurfaceShareService {
    state: SurfaceShareState,
    /// The socket's path on Linux, the pipe's on Windows.
    service_path: PathBuf,
    listener_thread: Option<thread::JoinHandle<()>>,
    shutdown_flag: Arc<AtomicBool>,
}

impl SurfaceShareService {
    pub fn new(state: SurfaceShareState, service_path: PathBuf) -> Self {
        Self {
            state,
            service_path,
            listener_thread: None,
            shutdown_flag: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Listen on a thread of the service's own, once this returns.
    pub fn start(&mut self) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        clear_the_way_for_the_socket_file(&self.service_path)?;

        let state = self.state.clone();
        let shutdown_flag = Arc::clone(&self.shutdown_flag);
        let service_path = self.service_path.clone();
        let (bound, whether_it_bound) = std::sync::mpsc::sync_channel(1);
        // The thread that binds is the one that accepts, as a named pipe asks for.
        let listener_thread =
            thread::spawn(move || match SurfaceShareListener::bind(&service_path) {
                Ok(listener) => {
                    let _ = bound.send(Ok(()));
                    run_listener(listener, state, shutdown_flag);
                }
                Err(failure) => {
                    let _ = bound.send(Err(failure));
                }
            });
        whether_it_bound
            .recv()
            .map_err(|_| "the listener thread ended before it listened".to_string())?
            .map_err(|failure| format!("Failed to listen at {:?}: {failure}", self.service_path))?;
        self.listener_thread = Some(listener_thread);

        tracing::info!(
            "[Surface share] surface service listening on {:?}",
            self.service_path
        );

        Ok(())
    }

    /// Hold checkouts back and serve viewers' asks for viewed frames through
    /// `engine_gpu`.
    pub fn reach_the_engine_gpu(&self, engine_gpu: Arc<dyn super::EngineGpuOfTheSurfaces>) {
        self.state.reach_the_engine_gpu(engine_gpu);
    }

    pub fn stop(&mut self) {
        // Before the join: a connection thread outlives the listener and
        // holds the state, so a source left in it would outlive the engine.
        self.state.stop_reaching_the_engine_gpu();
        self.shutdown_flag.store(true, Ordering::Relaxed);

        if let Some(handle) = self.listener_thread.take() {
            let _ = handle.join();
        }

        // A named pipe leaves nothing behind it.
        #[cfg(target_os = "linux")]
        if self.service_path.exists() {
            let _ = std::fs::remove_file(&self.service_path);
        }

        tracing::info!("[Surface share] surface service stopped");
    }
}

impl Drop for SurfaceShareService {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(target_os = "linux")]
fn clear_the_way_for_the_socket_file(socket_path: &std::path::Path) -> Result<(), String> {
    if socket_path.exists() {
        std::fs::remove_file(socket_path)
            .map_err(|e| format!("Failed to remove stale socket: {}", e))?;
    }
    if let Some(parent) = socket_path.parent() {
        create_an_owner_only_directory_and_its_missing_parents(parent)
            .map_err(|e| format!("Failed to create socket directory: {}", e))?;
    }
    Ok(())
}

fn run_listener(
    mut listener: SurfaceShareListener,
    state: SurfaceShareState,
    shutdown_flag: Arc<AtomicBool>,
) {
    loop {
        if shutdown_flag.load(Ordering::Relaxed) {
            break;
        }

        match listener.accept_within(ACCEPT_LOOP_SHUTDOWN_CHECK_INTERVAL) {
            Ok(Some(connection)) => {
                // Connections from the host runtime's own process are diagnostic / test
                // harnesses publishing surfaces over the wire — they intentionally
                // disconnect after registering, and the surfaces must persist for
                // subprocess consumers. The watchdog must skip these and only fire
                // on out-of-process subprocess connections. A client that could not
                // be named is taken for one, so a real cleanup is never skipped.
                let is_subprocess_peer = connection.client_process_id() != Some(std::process::id());
                let state = state.clone();
                thread::spawn(move || {
                    let mut connection_runtime_id: Option<String> = None;
                    // Every connection is a potential lease holder, in-process
                    // or not: a checkout carries no runtime_id, so the
                    // connection is the only identity its leases can be
                    // charged to.
                    let lease_holder = state.check_out_leases().mint_holder_id();
                    let mut claimant_process_handed_a_column: Option<GpuPoolClaimantProcess> = None;
                    let conn_result = handle_client_connection(
                        connection,
                        state.clone(),
                        &mut connection_runtime_id,
                        lease_holder,
                        &mut claimant_process_handed_a_column,
                    );
                    let the_service_dropped_the_connection = conn_result.is_err();
                    if let Err(e) = conn_result {
                        tracing::debug!("[Surface share] Client connection ended: {}", e);
                    }
                    // The system closes a crashed subprocess's end, which ends the
                    // read loop above, and its leases and registrations are released.
                    let subprocess_runtime_id =
                        connection_runtime_id.filter(|_| is_subprocess_peer);
                    release_what_a_closed_connection_held(
                        state.check_out_leases(),
                        lease_holder,
                        &lease_holder,
                        subprocess_runtime_id
                            .as_deref()
                            .map(|runtime_id| (&state as _, runtime_id)),
                    );
                    // Every connection the service drops is its claimant's
                    // fail-stop, and a column clears only once its process has
                    // exited, never on a connection closing alone.
                    if let Some(claimant_process) = claimant_process_handed_a_column {
                        claimant_process.clear_its_columns_once_it_has_exited(
                            state.check_out_leases().gpu_pool_claim_tables(),
                            the_service_dropped_the_connection,
                        );
                    }
                });
            }
            Ok(None) => {}
            Err(e) => {
                if shutdown_flag.load(Ordering::Relaxed) {
                    break;
                }
                tracing::warn!("[Surface share] accept error: {}", e);
                thread::sleep(std::time::Duration::from_millis(100));
            }
        }
    }
}

/// How long the idle accept loop goes before it looks at the shutdown flag.
/// It bounds only how late [`SurfaceShareService::stop`] is noticed — a
/// connection wakes the wait at once, since until its accept a helper's first
/// claim cannot be answered, and a frame from a shallow output pool can be
/// recycled in that time.
const ACCEPT_LOOP_SHUTDOWN_CHECK_INTERVAL: std::time::Duration =
    std::time::Duration::from_millis(50);

fn handle_client_connection(
    mut connection: AcceptedSurfaceShareConnection,
    state: SurfaceShareState,
    observed_runtime_id: &mut Option<String>,
    lease_holder: SurfaceCheckOutLeaseHolderId,
    claimant_process_handed_a_column: &mut Option<GpuPoolClaimantProcess>,
) -> Result<(), std::io::Error> {
    let mut pool_slot_keys_handed_memory = PoolSlotKeysHandedMemoryOnThisConnection::default();
    let peer_pid = connection.client_process_id();
    let bytes_read_from_the_peer = peer_pid.map(BytesReadFromAHelperProcess::of_the_process);
    // A peer that closed without waiting for its replies may have sent more
    // than was read so far: how it left a texture among it, which the next
    // reader's barrier names. What it sent is read to its end, answering none.
    // The connection is shut down first, which leaves what was sent to be read
    // and has a peer still there read the end of the stream, not wait for a
    // reply that never comes.
    let mut reply_not_sent: Option<std::io::Error> = None;

    loop {
        let received = match connection.next_request() {
            Ok(Some(received)) => received,
            Ok(None) => return reply_not_sent.map_or(Ok(()), Err),
            Err(failure) => return Err(reply_not_sent.unwrap_or(failure)),
        };
        if let Some(bytes_read_from_the_peer) = &bytes_read_from_the_peer {
            bytes_read_from_the_peer.count_a_request_read(received.bytes_read);
        }

        let request: serde_json::Value = serde_json::from_slice(&received.json).map_err(|e| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("Invalid JSON: {}", e),
            )
        })?;

        let op = request.get("op").and_then(|v| v.as_str()).unwrap_or("");
        if reply_not_sent.is_some() {
            if op == "update_layout" {
                handle_update_layout(&state, &request, lease_holder);
            }
            continue;
        }

        // Latch the runtime whose registrations the watchdog releases on
        // disconnect. Pure consumers (check_out only) carry none; a runtime
        // that registers and crashes is exactly the leak the watchdog cleans up.
        latch_the_first_named_runtime_id(observed_runtime_id, &request);

        let (mut response, reply_handles) = match op {
            "register" => handle_register(&state, &request, received.handles),
            // `lookup` and `check_out` return the same planes; only
            // `check_out` claims the frame. A lookup is the host reading its
            // own table — it holds nothing, so leasing it would pin a pool
            // slot no consumer is reading.
            "lookup" => handle_lookup(&state, &request),
            "check_out" => handle_check_out(
                &state,
                &request,
                lease_holder,
                peer_pid,
                &mut pool_slot_keys_handed_memory,
            ),
            "release_check_out" => handle_release_check_out(&state, &request, lease_holder),
            SURFACE_SHARE_CLAIM_TABLE_OF_GPU_POOL_OP => {
                match the_claimant_handed_columns_on_this_connection(
                    peer_pid,
                    claimant_process_handed_a_column,
                ) {
                    Ok(claimant) => handle_claim_table_of_gpu_pool(&state, &request, claimant),
                    Err(refusal) => (serde_json::json!({"error": refusal}), Vec::new()),
                }
            }
            SURFACE_SHARE_IMPORT_POOL_SLOT_OP => {
                handle_import_pool_slot(&state, &request, &mut pool_slot_keys_handed_memory)
            }
            SURFACE_SHARE_IMPORT_VIEWED_FRAME_OP => {
                handle_import_viewed_frame(&state, &request, &mut pool_slot_keys_handed_memory)
            }
            "unregister" | "release" => handle_unregister(&state, &request),
            "check_in" => handle_check_in(&state, &request, received.handles),
            "update_layout" => handle_update_layout(&state, &request, lease_holder),
            _ => (
                serde_json::json!({"error": format!("unknown operation: {}", op)}),
                Vec::new(),
            ),
        };

        pool_slot_keys_handed_memory.list_the_retired_ones_on_the_reply(&state, &mut response);

        let response_bytes = serde_json::to_vec(&response)
            .map_err(|e| std::io::Error::other(format!("Failed to serialize response: {}", e)))?;

        if let Err(e) = connection.reply(&response_bytes, &reply_handles) {
            connection.answer_nothing_more();
            reply_not_sent = Some(e);
        }
    }
}

/// The claimant this connection's peer claims as, held the first time it is
/// handed a column; refused when its process cannot be named or held.
fn the_claimant_handed_columns_on_this_connection(
    peer_pid: Option<u32>,
    claimant_process_handed_a_column: &mut Option<GpuPoolClaimantProcess>,
) -> Result<GpuPoolClaimantProcessId, String> {
    if let Some(claimant_process) = claimant_process_handed_a_column {
        return Ok(claimant_process.claimant());
    }
    let peer_pid = peer_pid.ok_or_else(|| {
        "the peer's process could not be named, so it is given no claimant column".to_string()
    })?;
    let claimant_process = GpuPoolClaimantProcess::hold_the_peer(peer_pid)?;
    let claimant = claimant_process.claimant();
    *claimant_process_handed_a_column = Some(claimant_process);
    Ok(claimant)
}
