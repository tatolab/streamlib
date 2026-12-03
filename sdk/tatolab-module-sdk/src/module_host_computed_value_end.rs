// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Safe Rust over the end of a computed value's built value: what a build opens, such as a device,
//! holds it, and once its device stops serving it, ends the value, so its node shows the device's
//! kind and the value is built again after the runtime's doubling wait.

use crate::module_host::{ModuleHost, ModuleHostError, ModuleHostLogLevel, refuse_unless_ok};
use crate::module_host_device_refusal::ModuleHostWhyTheDeviceRefused;
use crate::module_host_table_abi::{
    MODULE_HOST_TABLE_STATUS_EMPTY, ModuleHostTableComputedValueEndHandle,
    ModuleHostTableErrorMessage, ModuleHostTableStatus, ModuleHostTableUtf8,
};

/// Why a device stopped serving what a module opened on it, after it opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleHostDeviceStoppedServing {
    /// The device's reason, as a refusal at open names it.
    pub why: ModuleHostWhyTheDeviceRefused,
    /// The host's words for it.
    pub words: String,
}

/// What a liveness verb's `status` says: `None` while the device serves the stream, and why it
/// stopped once a device status says it did.
pub(crate) fn the_device_stopped_serving(
    verb: &'static str,
    status: ModuleHostTableStatus,
    error_message: &ModuleHostTableErrorMessage,
) -> Result<Option<ModuleHostDeviceStoppedServing>, ModuleHostError> {
    if let Some(why) = ModuleHostWhyTheDeviceRefused::of_the_status(status) {
        return Ok(Some(ModuleHostDeviceStoppedServing {
            why,
            words: error_message.message(),
        }));
    }
    refuse_unless_ok(verb, status, error_message)?;
    Ok(None)
}

/// The end of the value one build of the node's computed value returned, given back when dropped.
/// It ends only the value its build returned, and nothing once that value is replaced or ended.
#[derive(Debug)]
pub struct ModuleHostComputedValueEnd {
    module_host: ModuleHost,
    handle: ModuleHostTableComputedValueEndHandle,
}

impl ModuleHost {
    /// The end of the value the build of the node's computed value running on this thread
    /// returns; refused outside a build. Take it as the build opens what the value holds.
    pub fn the_end_of_the_value_being_built(
        &self,
    ) -> Result<ModuleHostComputedValueEnd, ModuleHostError> {
        let mut handle = ModuleHostTableComputedValueEndHandle { value: 0 };
        let mut error_message = ModuleHostTableErrorMessage::empty();
        // SAFETY: the node host is retained by `self`; every pointer is live for the call.
        let status = unsafe {
            (self
                .module_host_table
                .computed_value_end_of_the_value_being_built)(
                self.module_host_table.node_host,
                &mut handle,
                &mut error_message,
            )
        };
        refuse_unless_ok(
            "computed_value_end_of_the_value_being_built",
            status,
            &error_message,
        )?;
        Ok(ModuleHostComputedValueEnd {
            module_host: self.clone(),
            handle,
        })
    }
}

impl ModuleHostComputedValueEnd {
    /// End the value, its device having stopped serving it as `stopped` says, from any thread.
    /// Whether it ended it: not a value already replaced or ended, or one of a node that stopped.
    pub fn ended_by_its_device(
        &self,
        stopped: &ModuleHostDeviceStoppedServing,
    ) -> Result<bool, ModuleHostError> {
        let table = &self.module_host.module_host_table;
        let mut error_message = ModuleHostTableErrorMessage::empty();
        // SAFETY: the node host is retained; the handle is this value's own and the views are
        // live for the call.
        let status = unsafe {
            (table.computed_value_end_by_its_device)(
                table.node_host,
                self.handle,
                stopped.why.status_on_the_table(),
                ModuleHostTableUtf8::of(&stopped.words),
                &mut error_message,
            )
        };
        if status == MODULE_HOST_TABLE_STATUS_EMPTY {
            return Ok(false);
        }
        refuse_unless_ok("computed_value_end_by_its_device", status, &error_message)?;
        Ok(true)
    }
}

impl Drop for ModuleHostComputedValueEnd {
    fn drop(&mut self) {
        let table = &self.module_host.module_host_table;
        // SAFETY: gives back the end this value holds, once.
        unsafe { (table.computed_value_end_release)(table.node_host, self.handle) };
    }
}

/// What a device a module opens in a build of its node's computed value ends once the device
/// stops serving it: the value that build returns, so the node shows the device's kind and the
/// runtime opens the device again. It logs as it ends the value, under the module's own log
/// target.
#[derive(Debug)]
pub struct ModuleHostEndOfADevicesValue {
    module_host: ModuleHost,
    log_target: &'static str,
    /// `None` for a device opened outside a build, which nothing opens again.
    end: Option<ModuleHostComputedValueEnd>,
}

impl ModuleHostEndOfADevicesValue {
    /// The end of the value the build running on this thread returns, taken as `device` opens; a
    /// device opened outside a build is logged as one the runtime will not open again.
    pub fn taken_as_it_opens(
        module_host: &ModuleHost,
        log_target: &'static str,
        device: &str,
    ) -> Self {
        let end = match module_host.the_end_of_the_value_being_built() {
            Ok(end) => Some(end),
            Err(refusal) => {
                module_host.log(
                    ModuleHostLogLevel::Warn,
                    log_target,
                    &format!(
                        "{device}: if its device stops serving this node, the runtime will not \
                         open it again: {refusal}"
                    ),
                );
                None
            }
        };
        Self {
            module_host: module_host.clone(),
            log_target,
            end,
        }
    }

    /// `device`'s device stopped serving it as `stopped` says: log it and end the value. A device
    /// taken over by a later open of it by the same node ends nothing: that open is the value's
    /// next build, already under way.
    pub fn ended_by_its_device(&self, device: &str, stopped: &ModuleHostDeviceStoppedServing) {
        if stopped.why == ModuleHostWhyTheDeviceRefused::Busy {
            self.module_host.log(
                ModuleHostLogLevel::Info,
                self.log_target,
                &format!(
                    "{device}: a later open of its device took it over: {}",
                    stopped.words
                ),
            );
            return;
        }
        self.module_host.log(
            ModuleHostLogLevel::Error,
            self.log_target,
            &format!(
                "{device}: its device stopped serving this node, and the runtime opens it again: \
                 {}",
                stopped.words
            ),
        );
        let Some(end) = &self.end else {
            return;
        };
        if let Err(refusal) = end.ended_by_its_device(stopped) {
            self.module_host.log(
                ModuleHostLogLevel::Error,
                self.log_target,
                &format!("{device}: its value could not be ended: {refusal}"),
            );
        }
    }
}
