// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The process a claim table column was handed to, held so its column is
//! cleared only once that very process has exited, never a later process that
//! reuses its pid.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "linux")]
use linux::{AnotherProcessHeld, incarnation_of_this_process};
#[cfg(target_os = "windows")]
use windows::{AnotherProcessHeld, incarnation_of_this_process};

use crate::core::context::{GpuPoolClaimTables, GpuPoolClaimantProcessId};

/// A process handed a claimant column, which the service can stop and wait on.
pub(crate) struct GpuPoolClaimantProcess {
    claimant: GpuPoolClaimantProcessId,
    held_unless_it_is_this_process: Option<AnotherProcessHeld>,
}

impl GpuPoolClaimantProcess {
    /// Hold the process `pid` names while it runs, unless it is this process,
    /// which is never stopped. Refused when the process cannot be held or has
    /// already exited, since its column could then never clear.
    pub(crate) fn hold_the_peer(pid: u32) -> Result<Self, String> {
        let (incarnation_of_the_pid, held_unless_it_is_this_process) = if pid == std::process::id()
        {
            (incarnation_of_this_process()?, None)
        } else {
            let held = AnotherProcessHeld::hold(pid)?;
            (held.incarnation_of_its_pid()?, Some(held))
        };
        if let Some(held) = &held_unless_it_is_this_process
            && held.has_exited()
        {
            return Err(format!(
                "claimant process {pid} exited before it could be handed a column"
            ));
        }
        Ok(Self {
            claimant: GpuPoolClaimantProcessId {
                pid,
                incarnation_of_the_pid,
            },
            held_unless_it_is_this_process,
        })
    }

    /// The claimant this process claims as.
    pub(crate) fn claimant(&self) -> GpuPoolClaimantProcessId {
        self.claimant
    }

    /// Stop the process: the service dropped its connection, and a claimant
    /// left running could still read a slot whose column was cleared.
    pub(crate) fn kill(&self) {
        let Some(held) = &self.held_unless_it_is_this_process else {
            return;
        };
        if let Err(failure) = held.kill()
            && !held.has_exited()
        {
            tracing::warn!(
                "[Surface share] stopping claimant process {} failed: {failure}",
                self.claimant.pid
            );
        }
    }

    /// Block until the process has exited, answering whether it has; an
    /// exited process runs nothing, so nothing it claimed is still read. This
    /// process never exits under the service, so it answers `false`.
    pub(crate) fn wait_until_it_has_exited(&self) -> bool {
        let Some(held) = &self.held_unless_it_is_this_process else {
            return false;
        };
        held.wait_until_it_has_exited()
            .inspect_err(|failure| {
                tracing::warn!(
                    "[Surface share] waiting on claimant process {} failed: {failure}",
                    self.claimant.pid
                );
            })
            .is_ok()
    }

    /// Once the process has exited, clear its column in every claim table,
    /// stopping it first when the service dropped its connection. A process
    /// not seen to exit keeps its column.
    pub(crate) fn clear_its_columns_once_it_has_exited(
        self,
        claim_tables: &GpuPoolClaimTables,
        the_service_dropped_its_connection: bool,
    ) {
        if self.held_unless_it_is_this_process.is_none() {
            return;
        }
        if the_service_dropped_its_connection {
            self.kill();
        }
        if !self.wait_until_it_has_exited() {
            tracing::warn!(
                "[Surface share] claimant process {} was not seen to exit; its claim table \
                 columns stay held",
                self.claimant.pid
            );
            return;
        }
        let cleared_tables = claim_tables.clear_every_column_of_a_reaped_claimant(self.claimant);
        tracing::debug!(
            "[Surface share] claimant process {} exited; its column cleared in {cleared_tables} \
             claim tables",
            self.claimant.pid
        );
    }
}

#[cfg(test)]
mod tests;
