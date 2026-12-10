// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Engine-wide color-management primitives.
//!
//! Engine core math + kernel inputs are engine-ID-shaped — every
//! type re-exported here uses [`PrimariesId`] / [`TransferId`] /
//! [`MatrixId`] / [`RangeId`] rather than any wire enum. Consumers
//! translate their own wire flavor of the color description into
//! these IDs at their own call sites; the engine does not accept a
//! wire type in any public method signature.

pub mod colour_space_names;
pub mod h273_color_vui;
mod matrix;
mod resolve;
mod resolved;
mod tone;
mod transfer;

pub use h273_color_vui::{H273_UNSPECIFIED, H273ColorVui, ResolveH273ColorVuiDefaults};
pub use matrix::{
    RgbToYuvDecomposition, YuvToRgbDecomposition, rgb_to_yuv_matrix, yuv_to_rgb_matrix,
};
pub use resolve::resolve_color_defaults;
pub use resolved::{ColorSpaceKind, MatrixId, PrimariesId, RangeId, ResolvedColorInfo};
pub use tone::{bt2390_eetf_per_channel, bt2446a_inverse_per_channel};
pub use transfer::{
    TransferId, bt709_to_linear, from_linear, hlg_to_linear, linear_to_bt709, linear_to_hlg,
    linear_to_pq, linear_to_srgb, pq_to_linear, srgb_to_linear, to_linear,
};
