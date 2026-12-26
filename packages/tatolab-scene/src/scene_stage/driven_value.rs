// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

/// A value a wire drives a prim's attribute to, as the attribute composes it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DrivenValue {
    /// A scalar attribute: `float`, `double`, `int` or `bool`.
    Number(f64),
    /// A two-component attribute: `float2`.
    Pair([f64; 2]),
    /// A three-component attribute, such as a `color3f`, or the first element of an array of
    /// them, such as `primvars:displayColor`.
    Triple([f64; 3]),
    /// A four-component attribute: `float4`.
    Quadruple([f64; 4]),
    /// A `matrix4d`, as the transform that drives it: 16 numbers row by row, multiplying a
    /// column, so the fourth of each of the first three rows is the translation.
    Transform([f64; 16]),
}
