// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Acquiring a tensor storage buffer from the parent, on either floor: the
//! escalate op, then a checkout whose platform arm imports the memory.

use std::sync::Arc;

use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use pyo3::types::PyDict;
use streamlib::sdk::rhi::TensorStorageBufferLayout;

#[cfg(target_os = "linux")]
use super::escalate_round_trip_waiting_on_the_gpu_to_parent;
use super::{
    HelperCheckedOutStorageBuffer, HelperCheckedOutSurface, HelperProcessGpuExchangeClient,
    NodeOutputPoolRequest, escalate_round_trip_to_parent, pooled_frame_an_acquire_answered,
    response_field,
};

impl HelperProcessGpuExchangeClient {
    pub(crate) fn acquire_storage_buffer(
        self: &Arc<Self>,
        python: Python<'_>,
        tensor_layout: &TensorStorageBufferLayout,
        node_output_pool: Option<NodeOutputPoolRequest<'_>>,
    ) -> PyResult<HelperCheckedOutStorageBuffer> {
        let op = PyDict::new(python);
        op.set_item("op", "acquire_storage_buffer")?;
        op.set_item("shape", tensor_layout.shape())?;
        op.set_item("dtype", tensor_layout.element_type().wire_name())?;
        NodeOutputPoolRequest::write_onto_escalate_op(node_output_pool, python, &op)?;
        let response =
            escalate_round_trip_to_parent(python, &self.escalate_request_to_parent, &op)?;
        let surface_id: String = response_field(&response, "handle_id")?.extract()?;
        self.note_the_pooled_frame_an_acquire_answered(
            &surface_id,
            pooled_frame_an_acquire_answered(&response).as_ref(),
        )?;
        // Bound before the checkout, so a failed checkout or a malformed
        // answer still pays the release instead of stranding the allocation.
        let release_to_parent =
            self.release_debt_unless_pooled(python, node_output_pool, &surface_id);
        let checked_out = python.detach(|| self.check_out_and_import(&surface_id))?;
        let HelperCheckedOutSurface::StorageBuffer(mut checked_out_storage_buffer) = checked_out
        else {
            return Err(PyRuntimeError::new_err(format!(
                "acquire_storage_buffer's allocation {surface_id:?} checked out as another \
                 resource type; the parent registers a tensor as a storage_buffer"
            )));
        };
        if checked_out_storage_buffer.tensor_layout != *tensor_layout {
            return Err(PyRuntimeError::new_err(format!(
                "acquire_storage_buffer asked for {tensor_layout} and the parent registered {}",
                checked_out_storage_buffer.tensor_layout
            )));
        }
        checked_out_storage_buffer.writable = true;
        checked_out_storage_buffer.release_to_parent = release_to_parent;
        Ok(checked_out_storage_buffer)
    }

    /// Order `rewrite` of the tensor storage buffer `surface_id` with the
    /// engine, where the tensor is a one-off this helper acquired: as it
    /// begins, return once every submission of this helper's batches reading
    /// a storage buffer another process may import has completed, after which
    /// every batch binding the tensor is answered once it is done, until the
    /// rewrite ends. A pool slot orders nothing: a slot a batch reads is held
    /// from its producer until the batch's submission completes, so a slot
    /// handed out to write is one no submitted batch still reads.
    #[cfg(target_os = "linux")]
    pub(crate) fn order_a_tensor_rewrite(
        &self,
        python: Python<'_>,
        surface_id: &str,
        acquired_as_a_one_off: bool,
        rewrite: TensorRewrite,
    ) -> PyResult<()> {
        if !acquired_as_a_one_off {
            return Ok(());
        }
        let op = PyDict::new(python);
        op.set_item("op", "order_a_storage_buffer_rewrite")?;
        op.set_item("rewrite", rewrite.wire_name())?;
        op.set_item("surface_id", surface_id)?;
        escalate_round_trip_waiting_on_the_gpu_to_parent(
            python,
            &self.escalate_request_to_parent,
            &op,
        )
        .map(drop)
    }
}

/// Where a helper's rewrite in place of a tensor it acquired stands.
#[cfg(target_os = "linux")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TensorRewrite {
    /// A writable view of the tensor is about to be handed out.
    Begins,
    /// The writable view is closed, its writes ordered ahead.
    Ends,
}

#[cfg(target_os = "linux")]
impl TensorRewrite {
    fn wire_name(self) -> &'static str {
        match self {
            Self::Begins => "begins",
            Self::Ends => "ends",
        }
    }
}

/// The declared tensor layout a storage-buffer checkout carries, refusing a
/// missing or malformed `shape` or `dtype` by name.
pub(super) fn tensor_layout_of_a_check_out(
    surface_id: &str,
    response: &serde_json::Value,
) -> PyResult<TensorStorageBufferLayout> {
    TensorStorageBufferLayout::from_surface_share_fields(response).map_err(|refusal| {
        PyRuntimeError::new_err(format!("tensor surface {surface_id:?}: {refusal}"))
    })
}

#[cfg(test)]
mod tests {
    use super::tensor_layout_of_a_check_out;

    #[test]
    fn a_check_out_names_its_tensor_layout() {
        let layout = tensor_layout_of_a_check_out(
            "tensor-a",
            &serde_json::json!({"shape": [1, 3, 640, 640], "dtype": "float32"}),
        )
        .expect("a well-formed checkout parses");
        assert_eq!(layout.shape(), &[1, 3, 640, 640]);
        assert_eq!(layout.byte_size(), 3 * 640 * 640 * 4);
    }

    #[test]
    fn a_check_out_with_a_malformed_shape_is_refused_by_name() {
        pyo3::Python::initialize();
        let refusal = tensor_layout_of_a_check_out(
            "tensor-b",
            &serde_json::json!({"shape": [3, -1], "dtype": "float32"}),
        )
        .expect_err("a negative dimension is not a shape");
        assert!(refusal.to_string().contains("no shape"));
    }
}
