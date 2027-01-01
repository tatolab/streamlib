// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use pyo3::PyErr;
use pyo3::exceptions::PyValueError;

/// A window the AAC encoder refuses, by name.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("AacEncoder: {0}")]
pub struct AacEncoderRefusal(pub String);

impl From<AacEncoderRefusal> for PyErr {
    fn from(refusal: AacEncoderRefusal) -> Self {
        PyValueError::new_err(refusal.to_string())
    }
}
