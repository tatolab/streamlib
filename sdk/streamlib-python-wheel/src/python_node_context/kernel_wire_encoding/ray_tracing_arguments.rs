// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The wire shape of a ray-tracing kernel's stages, shader groups and
//! top-level acceleration structure instances.

use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};

use super::super::kernels::PythonAccelerationStructureHandle;
use super::{
    RAY_TRACING_GROUP_KIND_WIRE_NAMES, RAY_TRACING_SHADER_STAGE_WIRE_NAMES,
    RAY_TRACING_STAGE_INDEX_NONE, encode_lowercase_hex, mapping_argument_entry,
    named_bits_to_wire_bitmask, optional_string_in, optional_u32_in, parse_wire_vocabulary_word,
    refuse_unaccepted_mapping_keys,
};

/// The keys one entry of the `stages` argument accepts.
const RAY_TRACING_STAGE_ARGUMENT_KEYS: &[&str] = &["entry_point", "source", "spirv", "stage"];

/// Turn `stages=[…]` into the wire's shader-stage array.
///
/// `source` and `spirv` both travel: exactly-one-of is refused host-side, in
/// the one place that rule is written.
pub(in super::super) fn ray_tracing_stages_to_wire<'py>(
    python: Python<'py>,
    stages: &Bound<'_, PyAny>,
) -> PyResult<Bound<'py, PyList>> {
    let wire = PyList::empty(python);
    for (index, stage) in stages.try_iter()?.enumerate() {
        let stage = mapping_argument_entry("stage", index, &stage?)?;
        refuse_unaccepted_mapping_keys(
            &format!("stage {index}"),
            &stage,
            RAY_TRACING_STAGE_ARGUMENT_KEYS,
        )?;
        let named_stage = optional_string_in(&stage, "stage")?.ok_or_else(|| {
            PyValueError::new_err(format!(
                "stage {index} names no `stage`; every shader module says which stage it fills"
            ))
        })?;
        let spirv: Vec<u8> = match stage.get_item("spirv")? {
            Some(blob) => blob.extract()?,
            None => Vec::new(),
        };
        let entry = PyDict::new(python);
        entry.set_item(
            "stage",
            parse_wire_vocabulary_word(
                "ray-tracing stage",
                &named_stage,
                RAY_TRACING_SHADER_STAGE_WIRE_NAMES,
            )?,
        )?;
        entry.set_item(
            "source",
            optional_string_in(&stage, "source")?.unwrap_or_default(),
        )?;
        entry.set_item("spv_hex", encode_lowercase_hex(&spirv))?;
        entry.set_item(
            "entry_point",
            optional_string_in(&stage, "entry_point")?.unwrap_or_else(|| "main".to_string()),
        )?;
        wire.append(entry)?;
    }
    Ok(wire)
}

/// The keys one entry of the `groups` argument accepts.
const RAY_TRACING_GROUP_ARGUMENT_KEYS: &[&str] = &[
    "any_hit_stage",
    "closest_hit_stage",
    "general_stage",
    "intersection_stage",
    "kind",
];

/// Turn `groups=[…]` into the wire's shader-group array.
///
/// A group names its stages by index into the `stages` argument — the shader
/// binding table is built in this order, and two modules can fill the same
/// stage, so there is no name to use instead. Absent indices become the wire's
/// sentinel here rather than in the caller's source.
pub(in super::super) fn ray_tracing_shader_groups_to_wire<'py>(
    python: Python<'py>,
    groups: &Bound<'_, PyAny>,
    stage_count: usize,
) -> PyResult<Bound<'py, PyList>> {
    let wire = PyList::empty(python);
    for (index, group) in groups.try_iter()?.enumerate() {
        let group = mapping_argument_entry("group", index, &group?)?;
        refuse_unaccepted_mapping_keys(
            &format!("group {index}"),
            &group,
            RAY_TRACING_GROUP_ARGUMENT_KEYS,
        )?;
        let kind = optional_string_in(&group, "kind")?
            .ok_or_else(|| PyValueError::new_err(format!("group {index} names no `kind`")))?;
        let kind = parse_wire_vocabulary_word(
            "shader group kind",
            &kind,
            RAY_TRACING_GROUP_KIND_WIRE_NAMES,
        )?;

        let named_stage = |key: &str| -> PyResult<Option<u32>> {
            let Some(stage_index) = optional_u32_in(&group, key)? else {
                return Ok(None);
            };
            if stage_index as usize >= stage_count {
                return Err(PyValueError::new_err(format!(
                    "group {index} names {key} {stage_index}, and only {stage_count} shader \
                     module(s) were supplied"
                )));
            }
            Ok(Some(stage_index))
        };
        let general = named_stage("general_stage")?;
        let closest_hit = named_stage("closest_hit_stage")?;
        let any_hit = named_stage("any_hit_stage")?;
        let intersection = named_stage("intersection_stage")?;

        match kind {
            "general" if general.is_none() => {
                return Err(PyValueError::new_err(format!(
                    "group {index} is `general` and names no `general_stage`; a general group is \
                     the one ray-gen, miss or callable module it points at"
                )));
            }
            "triangles_hit" if closest_hit.is_none() && any_hit.is_none() => {
                return Err(PyValueError::new_err(format!(
                    "group {index} is `triangles_hit` and names neither `closest_hit_stage` nor \
                     `any_hit_stage`; a hit group needs at least one of them"
                )));
            }
            "procedural_hit" if intersection.is_none() => {
                return Err(PyValueError::new_err(format!(
                    "group {index} is `procedural_hit` and names no `intersection_stage`, which \
                     is the module a procedural group intersects with"
                )));
            }
            _ => {}
        }

        let entry = PyDict::new(python);
        entry.set_item("kind", kind)?;
        entry.set_item(
            "general_stage",
            general.unwrap_or(RAY_TRACING_STAGE_INDEX_NONE),
        )?;
        entry.set_item(
            "closest_hit_stage",
            closest_hit.unwrap_or(RAY_TRACING_STAGE_INDEX_NONE),
        )?;
        entry.set_item(
            "any_hit_stage",
            any_hit.unwrap_or(RAY_TRACING_STAGE_INDEX_NONE),
        )?;
        entry.set_item(
            "intersection_stage",
            intersection.unwrap_or(RAY_TRACING_STAGE_INDEX_NONE),
        )?;
        wire.append(entry)?;
    }
    Ok(wire)
}

/// The keys one entry of `build_tlas`'s `instances` argument accepts.
const TLAS_INSTANCE_ARGUMENT_KEYS: &[&str] = &[
    "blas",
    "custom_index",
    "flags",
    "mask",
    "sbt_record_offset",
    "transform",
];

/// The `VkGeometryInstanceFlagsKHR` bits an instance can name, spelled rather
/// than passed as a raw mask.
const GEOMETRY_INSTANCE_FLAG_WIRE_BITS: &[(&str, u32)] = &[
    ("triangle_facing_cull_disable", 1),
    ("triangle_flip_facing", 2),
    ("force_opaque", 4),
    ("force_no_opaque", 8),
];

/// Row-major 3×4 identity — where an instance that names no transform sits.
pub(super) const IDENTITY_TLAS_INSTANCE_TRANSFORM: [f32; 12] = [
    1.0, 0.0, 0.0, 0.0, //
    0.0, 1.0, 0.0, 0.0, //
    0.0, 0.0, 1.0, 0.0,
];

/// The widest value an instance's 24-bit `gl_InstanceCustomIndexEXT` can carry.
/// The host masks the high byte off silently, so it is refused here.
const WIDEST_TLAS_INSTANCE_CUSTOM_INDEX: u32 = 0x00ff_ffff;

/// Turn `instances=[…]` into the wire's TLAS instance array.
pub(in super::super) fn tlas_instances_to_wire<'py>(
    python: Python<'py>,
    instances: &Bound<'_, PyAny>,
) -> PyResult<Bound<'py, PyList>> {
    let wire = PyList::empty(python);
    for (index, instance) in instances.try_iter()?.enumerate() {
        let instance = mapping_argument_entry("instance", index, &instance?)?;
        refuse_unaccepted_mapping_keys(
            &format!("instance {index}"),
            &instance,
            TLAS_INSTANCE_ARGUMENT_KEYS,
        )?;
        let named_blas = instance.get_item("blas")?.ok_or_else(|| {
            PyValueError::new_err(format!(
                "instance {index} names no `blas`; an instance places one bottom-level structure \
                 in the scene"
            ))
        })?;
        let bottom_level = named_blas
            .extract::<PyRef<'_, PythonAccelerationStructureHandle>>()
            .map_err(|_| {
                PyTypeError::new_err(format!(
                    "instance {index}'s `blas` must be the handle `build_triangles_blas` returned"
                ))
            })?;
        if bottom_level.is_top_level {
            return Err(PyValueError::new_err(format!(
                "instance {index}'s `blas` is a top-level structure; an instance places a \
                 bottom-level one, and the top-level structure is what a trace binds"
            )));
        }
        let transform: Vec<f32> = match instance.get_item("transform")? {
            Some(transform) => transform.extract()?,
            None => IDENTITY_TLAS_INSTANCE_TRANSFORM.to_vec(),
        };
        if transform.len() != 12 {
            return Err(PyValueError::new_err(format!(
                "instance {index}'s transform has {} floats; it is a row-major 3×4 affine, so \
                 exactly 12",
                transform.len()
            )));
        }
        let mask = optional_u32_in(&instance, "mask")?.unwrap_or(0xff);
        if mask > 0xff {
            return Err(PyValueError::new_err(format!(
                "instance {index}'s mask is {mask}; a visibility mask is 8-bit, and a ray hits \
                 the instance when `mask & cull_mask` is non-zero"
            )));
        }
        let custom_index = optional_u32_in(&instance, "custom_index")?.unwrap_or(0);
        if custom_index > WIDEST_TLAS_INSTANCE_CUSTOM_INDEX {
            return Err(PyValueError::new_err(format!(
                "instance {index}'s custom_index is {custom_index}; it reaches hit shaders as a \
                 24-bit `gl_InstanceCustomIndexEXT`, so anything above \
                 {WIDEST_TLAS_INSTANCE_CUSTOM_INDEX} would arrive truncated"
            )));
        }
        let flags = match instance.get_item("flags")? {
            Some(named_flags) => named_bits_to_wire_bitmask(
                "geometry instance flag",
                &named_flags,
                GEOMETRY_INSTANCE_FLAG_WIRE_BITS,
            )?,
            None => 0,
        };

        let entry = PyDict::new(python);
        entry.set_item("blas_id", bottom_level.acceleration_structure_id.as_str())?;
        entry.set_item("transform", transform)?;
        entry.set_item("mask", mask)?;
        entry.set_item("custom_index", custom_index)?;
        entry.set_item(
            "sbt_record_offset",
            optional_u32_in(&instance, "sbt_record_offset")?.unwrap_or(0),
        )?;
        entry.set_item("flags", flags)?;
        wire.append(entry)?;
    }
    Ok(wire)
}
