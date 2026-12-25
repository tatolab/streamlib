// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The surface-sharing connection to the runtime, memory crossing it as handles.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::Mutex;
use streamlib_surface_client::{
    BorrowedSurfaceShareHandle, OwnedSurfaceShareHandle, SurfaceShareConnection,
};

use crate::{
    PoolSlotImportsByPoolSlot, SURFACE_SHARE_CONNECTIONS_SET_ASIDE_AT_MOST,
    SURFACE_SHARE_RESPONSE_TIMEOUT,
};

/// What memory crosses the surface-share channel as.
pub type SurfaceShareTransferredHandle = OwnedSurfaceShareHandle;

/// One importer's connection to the surface-sharing service, and the pool slot
/// imports made over it.
pub struct SurfaceShareConnectionOfThisImporter<PoolSlotImport> {
    surface_share_service_path: PathBuf,
    /// Opened at the first request. Taken out for each exchange and put back
    /// only on success, so a stream with half a frame in it is dropped rather
    /// than reused.
    open_connection: Mutex<Option<SurfaceShareConnection>>,
    /// Connections whose request failed while the service still held them
    /// open — an answer that outwaited [`SURFACE_SHARE_RESPONSE_TIMEOUT`], or
    /// one this process could not take in — held open and never used again:
    /// the service releases every claim a connection holds once it closes,
    /// and frames this importer still reads were claimed on them.
    connections_set_aside_after_a_failure: Mutex<Vec<SurfaceShareConnection>>,
    /// Each pool slot's import, made on the first frame over the slot and
    /// reused by every later one. Holding one does not pin a slot — only a
    /// frame's checkout lease or claim does — and the service names each slot
    /// the engine retires on this connection, which drops it here. Emptied
    /// whenever the connection is replaced, since the notices of the slots it
    /// held would have come on the connection that is gone.
    pool_slot_imports_by_pool_slot: Arc<PoolSlotImportsByPoolSlot<PoolSlotImport>>,
}

impl<PoolSlotImport: Clone + Send + Sync + 'static>
    SurfaceShareConnectionOfThisImporter<PoolSlotImport>
{
    /// A connection to the surface-sharing service at
    /// `surface_share_service_path`, opened at the first request.
    pub fn new(surface_share_service_path: PathBuf) -> Self {
        Self {
            surface_share_service_path,
            open_connection: Mutex::new(None),
            connections_set_aside_after_a_failure: Mutex::new(Vec::new()),
            pool_slot_imports_by_pool_slot: Arc::default(),
        }
    }

    /// The path this connection reaches the service at.
    pub fn surface_share_service_path(&self) -> &Path {
        &self.surface_share_service_path
    }

    /// The pool slot imports made over this connection.
    pub fn pool_slot_imports_by_pool_slot(&self) -> &PoolSlotImportsByPoolSlot<PoolSlotImport> {
        &self.pool_slot_imports_by_pool_slot
    }

    /// One request and its answer, with no handles sent.
    pub fn request(
        &self,
        request: &serde_json::Value,
    ) -> Result<(serde_json::Value, Vec<SurfaceShareTransferredHandle>), String> {
        let (response, received_handles, ()) = self.exchange(request, &[], |_| ())?;
        Ok((response, received_handles))
    }

    /// The one exchange every surface-share request makes, with
    /// `outbound_handles` riding the request — each opens again in the
    /// service, and the caller keeps its own.
    /// `while_the_connection_is_held` runs on the answer before the
    /// connection is free for another request, so what it records is ordered
    /// against the retirement notice of every later reply.
    ///
    /// Every pool slot import is dropped whenever the connection is replaced:
    /// the service lists a retired slot only on the connection it handed the
    /// slot's memory to.
    pub fn exchange<DecidedWhileTheConnectionIsHeld>(
        &self,
        request: &serde_json::Value,
        outbound_handles: &[BorrowedSurfaceShareHandle<'_>],
        while_the_connection_is_held: impl FnOnce(&serde_json::Value) -> DecidedWhileTheConnectionIsHeld,
    ) -> Result<
        (
            serde_json::Value,
            Vec<SurfaceShareTransferredHandle>,
            DecidedWhileTheConnectionIsHeld,
        ),
        String,
    > {
        let mut open_connection = self.open_connection.lock();
        let stream = match open_connection.take() {
            Some(open_project) => open_project,
            None => self.open_a_fresh_connection()?,
        };
        let (response, received_handles) = match streamlib_surface_client::send_request_with_handles(
            &stream,
            request,
            outbound_handles,
            streamlib_surface_client::MAX_SURFACE_SHARE_HANDLES,
        ) {
            Ok(answered) => answered,
            Err(io_failure) if io_failure.kind() == std::io::ErrorKind::UnexpectedEof => {
                self.pool_slot_imports_by_pool_slot.drop_every_import();
                return Err(format!(
                    "the surface-share service closed the connection mid-request: {io_failure}"
                ));
            }
            Err(io_failure) => {
                self.connections_set_aside_after_a_failure
                    .lock()
                    .push(stream);
                self.pool_slot_imports_by_pool_slot.drop_every_import();
                let timed_out = matches!(
                    io_failure.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                );
                return Err(if timed_out {
                    format!(
                        "the surface-share service did not answer within {} s; this importer set \
                         that connection aside, keeping the frames it claimed on it held until it \
                         stops, and opens a new one on its next request",
                        SURFACE_SHARE_RESPONSE_TIMEOUT.as_secs()
                    )
                } else {
                    format!(
                        "the surface-share request failed: {io_failure}; this importer set that \
                         connection aside, keeping the frames it claimed on it held until it \
                         stops, and opens a new one on its next request"
                    )
                });
            }
        };
        self.pool_slot_imports_by_pool_slot
            .drop_the_pool_slots_a_reply_lists_as_retired(&response);
        let decided_while_the_connection_is_held = while_the_connection_is_held(&response);
        *open_connection = Some(stream);
        Ok((
            response,
            received_handles,
            decided_while_the_connection_is_held,
        ))
    }

    fn open_a_fresh_connection(&self) -> Result<SurfaceShareConnection, String> {
        let connections_set_aside = self.connections_set_aside_after_a_failure.lock().len();
        if connections_set_aside >= SURFACE_SHARE_CONNECTIONS_SET_ASIDE_AT_MOST {
            return Err(format!(
                "the surface-share service has failed {connections_set_aside} requests, so \
                 this importer asks it nothing more; the connections it set aside stay open, \
                 keeping the frames claimed on them held, until this importer stops"
            ));
        }
        let opened_project =
            streamlib_surface_client::connect_to_surface_share(&self.surface_share_service_path)
                .map_err(|connect_failure| {
                    format!(
                        "could not reach the surface-share service at {}: {connect_failure}. The \
                         runtime runs that service; if it is gone, so is the runtime",
                        self.surface_share_service_path.display(),
                    )
                })?;
        opened_project
            .set_read_timeout(Some(SURFACE_SHARE_RESPONSE_TIMEOUT))
            .and_then(|()| opened_project.set_write_timeout(Some(SURFACE_SHARE_RESPONSE_TIMEOUT)))
            .map_err(|timeout_failure| {
                format!(
                    "could not bound how long the surface-share service at {} may take to accept a request and answer it: \
                     {timeout_failure}",
                    self.surface_share_service_path.display(),
                )
            })?;
        self.pool_slot_imports_by_pool_slot.drop_every_import();
        Ok(opened_project)
    }
}

#[cfg(feature = "test-support")]
impl<PoolSlotImport: Clone + Send + Sync + 'static>
    SurfaceShareConnectionOfThisImporter<PoolSlotImport>
{
    /// Take the open connection out, so the next request opens a fresh one.
    pub fn take_the_open_connection(&self) -> Option<SurfaceShareConnection> {
        self.open_connection.lock().take()
    }
}

#[cfg(test)]
mod surface_share_exchange_tests;
#[cfg(all(test, target_os = "linux"))]
mod surface_share_response_timeout_tests;
