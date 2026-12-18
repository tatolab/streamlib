// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde::{Deserialize, Serialize};

/// Order a raw-handle export of a texture or a pixel buffer before the
/// helper hands the handle out, as the escalate handler
/// `handle_order_a_raw_handle_export` states.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestOrderARawHandleExport {
    /// Correlates request with response. UUID string.
    pub(crate) request_id: String,

    /// The id of the texture or pixel buffer whose memory the helper hands
    /// out.
    pub(crate) surface_id: String,

    /// Whether `surface_id` names a pixel buffer; a texture where absent.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) of_a_pixel_buffer: bool,
}
