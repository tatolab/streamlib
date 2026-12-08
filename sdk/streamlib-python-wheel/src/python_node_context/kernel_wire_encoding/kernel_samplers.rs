// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The wire shape of the samplers a compute or graphics kernel's
//! sampled-texture bindings read through.

use pyo3::exceptions::PyTypeError;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};

use super::{
    optional_string_in, optional_u32_in, parse_wire_vocabulary_word, refuse_unaccepted_mapping_keys,
};

/// The keys one binding's sampler mapping accepts.
const KERNEL_SAMPLER_ARGUMENT_KEYS: &[&str] = &["address", "anisotropy", "filter", "mipmap"];
const KERNEL_SAMPLER_ADDRESS_WIRE_NAMES: &[&str] = &["clamp_to_edge", "mirrored_repeat", "repeat"];
const KERNEL_SAMPLER_FILTER_WIRE_NAMES: &[&str] = &["linear", "nearest"];
const KERNEL_SAMPLER_MIPMAP_WIRE_NAMES: &[&str] = &["base_level_only", "linear", "nearest"];

/// Turn `samplers={"binding": {...}}` into the wire's sampler array, one entry
/// per named binding.
///
/// A key the mapping leaves out takes the trilinear default: `filter` and
/// `mipmap` `"linear"`, `address` `"clamp_to_edge"`, `anisotropy` 1 (off).
/// Which bindings take a sampler, and which anisotropy the device serves, are
/// refused host-side, where the reflected shaders and the device are known.
pub(in super::super) fn kernel_samplers_to_wire<'py>(
    python: Python<'py>,
    samplers: Option<&Bound<'_, PyDict>>,
) -> PyResult<Bound<'py, PyList>> {
    let wire = PyList::empty(python);
    let Some(samplers) = samplers else {
        return Ok(wire);
    };
    for (name, sampler) in samplers.iter() {
        let name: String = name.extract()?;
        let sampler = sampler.cast::<PyDict>().cloned().map_err(|_| {
            PyTypeError::new_err(format!("the sampler for binding {name:?} must be a dict"))
        })?;
        let label = format!("the sampler for binding {name:?}");
        refuse_unaccepted_mapping_keys(&label, &sampler, KERNEL_SAMPLER_ARGUMENT_KEYS)?;
        let entry = PyDict::new(python);
        entry.set_item(
            "address",
            parse_wire_vocabulary_word(
                "sampler address",
                &optional_string_in(&sampler, "address")?
                    .unwrap_or_else(|| "clamp_to_edge".to_string()),
                KERNEL_SAMPLER_ADDRESS_WIRE_NAMES,
            )?,
        )?;
        entry.set_item(
            "anisotropy",
            optional_u32_in(&sampler, "anisotropy")?.unwrap_or(1),
        )?;
        entry.set_item(
            "filter",
            parse_wire_vocabulary_word(
                "sampler filter",
                &optional_string_in(&sampler, "filter")?.unwrap_or_else(|| "linear".to_string()),
                KERNEL_SAMPLER_FILTER_WIRE_NAMES,
            )?,
        )?;
        entry.set_item(
            "mipmap",
            parse_wire_vocabulary_word(
                "sampler mipmap",
                &optional_string_in(&sampler, "mipmap")?.unwrap_or_else(|| "linear".to_string()),
                KERNEL_SAMPLER_MIPMAP_WIRE_NAMES,
            )?,
        )?;
        entry.set_item("name", name)?;
        wire.append(entry)?;
    }
    Ok(wire)
}
