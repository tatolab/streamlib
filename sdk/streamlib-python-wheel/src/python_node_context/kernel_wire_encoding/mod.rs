// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};

use super::format_vocabulary::parse_texture_format_name;
use super::geometry_buffer::PythonGeometryBuffer;
use super::kernels::{
    PythonAccelerationStructureHandle, ReflectedKernelBinding, bound_surface_id,
    reflected_binding_names,
};
use crate::python_helper_process_pixel_exchange::HelperProcessUniformBufferFill;

/// Lowercase hex, no `0x`, no separators — the encoding every escalate blob
/// field uses.
pub(super) fn encode_lowercase_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(
        String::with_capacity(bytes.len() * 2),
        |mut encoded, byte| {
            let _ = write!(encoded, "{byte:02x}");
            encoded
        },
    )
}

/// A geometry blob as the wire carries it: little-endian `f32`s, lowercase hex.
pub(super) fn encode_little_endian_f32_hex(values: &[f32]) -> String {
    encode_lowercase_hex(
        &values
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect::<Vec<u8>>(),
    )
}

/// An index blob as the wire carries it: little-endian `u32`s, lowercase hex.
pub(super) fn encode_little_endian_u32_hex(values: &[u32]) -> String {
    encode_lowercase_hex(
        &values
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect::<Vec<u8>>(),
    )
}

/// One word of a fixed wire vocabulary, or the refusal naming the whole set.
///
/// Every enum the escalate wire spells travels as a string the host parses, so
/// checking the spelling here is what keeps a typo on the caller's own stack
/// rather than arriving as an escalate failure a round trip later.
fn parse_wire_vocabulary_word(
    vocabulary_label: &str,
    supplied: &str,
    accepted: &[&'static str],
) -> PyResult<&'static str> {
    accepted
        .iter()
        .find(|known| **known == supplied)
        .copied()
        .ok_or_else(|| {
            PyValueError::new_err(format!(
                "unknown {vocabulary_label} {supplied:?}; the accepted spellings are {}",
                accepted.join(", ")
            ))
        })
}

/// The binding kinds a compute kernel's wire spells.
const COMPUTE_BINDING_KIND_WIRE_NAMES: &[&str] = &[
    ACCELERATION_STRUCTURE_BINDING_KIND_WIRE_NAME,
    "sampled_image",
    "sampled_texture",
    "storage_buffer",
    "storage_image",
    UNIFORM_BUFFER_BINDING_KIND_WIRE_NAME,
];

/// The binding kinds a graphics kernel's wire spells. No `sampled_image`: the
/// graphics pipeline has no samplerless-texture descriptor.
pub(super) const GRAPHICS_BINDING_KIND_WIRE_NAMES: &[&str] = &[
    "sampled_texture",
    "storage_buffer",
    "storage_image",
    UNIFORM_BUFFER_BINDING_KIND_WIRE_NAME,
];

/// The binding kinds a ray-tracing kernel's wire spells.
pub(super) const RAY_TRACING_BINDING_KIND_WIRE_NAMES: &[&str] = &[
    ACCELERATION_STRUCTURE_BINDING_KIND_WIRE_NAME,
    "sampled_texture",
    "storage_buffer",
    "storage_image",
    UNIFORM_BUFFER_BINDING_KIND_WIRE_NAME,
];

/// The one binding kind whose value is an acceleration structure rather than a
/// surface, which is why the dispatch path branches on it by name.
const ACCELERATION_STRUCTURE_BINDING_KIND_WIRE_NAME: &str = "acceleration_structure";

/// The kind of a binding a draw fills from its own bytes rather than a surface.
const UNIFORM_BUFFER_BINDING_KIND_WIRE_NAME: &str = "uniform_buffer";

/// The stage bits a graphics binding declaration may name. Host counterpart:
/// `GraphicsShaderStageFlags`.
pub(super) const GRAPHICS_SHADER_STAGE_WIRE_BITS: &[(&str, u32)] =
    &[("vertex", 1), ("fragment", 2)];

/// The stage bits a ray-tracing binding declaration may name. Host
/// counterpart: `RayTracingShaderStageFlags`.
pub(super) const RAY_TRACING_SHADER_STAGE_WIRE_BITS: &[(&str, u32)] = &[
    ("ray_gen", 1),
    ("miss", 2),
    ("closest_hit", 4),
    ("any_hit", 8),
    ("intersection", 16),
    ("callable", 32),
];

/// The stages a ray-tracing kernel's shader modules may fill.
const RAY_TRACING_SHADER_STAGE_WIRE_NAMES: &[&str] = &[
    "any_hit",
    "callable",
    "closest_hit",
    "intersection",
    "miss",
    "ray_gen",
];

/// The shader-group kinds a ray-tracing kernel's binding table is built from.
const RAY_TRACING_GROUP_KIND_WIRE_NAMES: &[&str] = &["general", "procedural_hit", "triangles_hit"];

/// What a shader group's stage index carries when the group names no stage
/// there. Every stage-index field is present on the wire, so absent needs a
/// value; host counterpart: `RAY_TRACING_STAGE_INDEX_NONE`.
const RAY_TRACING_STAGE_INDEX_NONE: u32 = u32::MAX;

/// Turn a sequence of spelled-out names into the bitmask the wire carries.
///
/// Every bitmask the escalate wire carries — a binding's stage visibility, a
/// TLAS instance's geometry flags — is spelled here rather than handed over as
/// a raw integer, so a caller never writes a bit position. An empty sequence is
/// an empty mask, which for stages asserts nothing and lets reflection stand.
fn named_bits_to_wire_bitmask(
    vocabulary_label: &str,
    named: &Bound<'_, PyAny>,
    bit_vocabulary: &[(&'static str, u32)],
) -> PyResult<u32> {
    let accepted: Vec<&'static str> = bit_vocabulary.iter().map(|(name, _)| *name).collect();
    let mut mask = 0u32;
    for name in named.try_iter()? {
        let name: String = name?.extract()?;
        let named = parse_wire_vocabulary_word(vocabulary_label, &name, &accepted)?;
        mask |= bit_vocabulary
            .iter()
            .find(|(candidate, _)| *candidate == named)
            .map_or(0, |(_, bit)| *bit);
    }
    Ok(mask)
}

/// Turn `{name: kind}` into the wire's declaration array.
pub(super) fn declared_compute_bindings_to_wire<'py>(
    python: Python<'py>,
    declared: Option<&Bound<'py, PyDict>>,
) -> PyResult<Bound<'py, PyList>> {
    let wire = PyList::empty(python);
    if let Some(declared) = declared {
        for (name, kind) in declared.iter() {
            let name: String = name.extract()?;
            let kind: String = kind.extract()?;
            let entry = PyDict::new(python);
            entry.set_item("name", name)?;
            entry.set_item(
                "kind",
                parse_wire_vocabulary_word(
                    "compute binding kind",
                    &kind,
                    COMPUTE_BINDING_KIND_WIRE_NAMES,
                )?,
            )?;
            wire.append(entry)?;
        }
    }
    Ok(wire)
}

/// Turn `{name: kind}` or `{name: (kind, stages)}` into the wire's declaration
/// array, for a kernel kind whose bindings carry a stage mask.
///
/// Graphics and ray tracing differ only in which two vocabularies they name,
/// which is also why the host reconciles both through one function.
pub(super) fn declared_staged_kernel_bindings_to_wire<'py>(
    python: Python<'py>,
    declared: Option<&Bound<'py, PyDict>>,
    binding_kind_label: &str,
    binding_kind_vocabulary: &[&'static str],
    stage_label: &str,
    stage_bits: &[(&'static str, u32)],
) -> PyResult<Bound<'py, PyList>> {
    let wire = PyList::empty(python);
    let Some(declared) = declared else {
        return Ok(wire);
    };
    for (name, declaration) in declared.iter() {
        let name: String = name.extract()?;
        let (kind, stages) = match declaration.extract::<String>() {
            Ok(kind) => (kind, 0),
            Err(_) => {
                let (kind, named_stages) = declaration
                    .extract::<(String, Bound<'_, PyAny>)>()
                    .map_err(|_| {
                        PyTypeError::new_err(format!(
                            "binding {name:?} must be declared as a kind, or as a (kind, stages) \
                             pair naming the stages that read it"
                        ))
                    })?;
                (
                    kind,
                    named_bits_to_wire_bitmask(stage_label, &named_stages, stage_bits)?,
                )
            }
        };
        let entry = PyDict::new(python);
        entry.set_item("name", name)?;
        entry.set_item(
            "kind",
            parse_wire_vocabulary_word(binding_kind_label, &kind, binding_kind_vocabulary)?,
        )?;
        entry.set_item("stages", stages)?;
        wire.append(entry)?;
    }
    Ok(wire)
}

/// One entry of a list-of-mappings argument, refused by name when it is not a
/// mapping.
fn mapping_argument_entry<'py>(
    argument_label: &str,
    index: usize,
    entry: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyDict>> {
    entry
        .cast::<PyDict>()
        .cloned()
        .map_err(|_| PyTypeError::new_err(format!("{argument_label} {index} must be a dict")))
}

/// Refuse a mapping carrying a key this argument does not accept.
///
/// A misspelled key would otherwise travel as an absent one the wire fills with
/// a default, which is the silently-wrong-result shape.
fn refuse_unaccepted_mapping_keys(
    mapping_label: &str,
    mapping: &Bound<'_, PyDict>,
    accepted: &[&str],
) -> PyResult<()> {
    for key in mapping.keys() {
        let key: String = key.extract()?;
        if !accepted.contains(&key.as_str()) {
            return Err(PyValueError::new_err(format!(
                "{mapping_label} was given an unknown key {key:?}; it accepts {}",
                accepted.join(", ")
            )));
        }
    }
    Ok(())
}

/// The `u32` at `key`, or `None` when the mapping does not carry it.
fn optional_u32_in(mapping: &Bound<'_, PyDict>, key: &str) -> PyResult<Option<u32>> {
    match mapping.get_item(key)? {
        Some(value) => Ok(Some(value.extract()?)),
        None => Ok(None),
    }
}

/// The string at `key`, or `None` when the mapping does not carry it.
fn optional_string_in(mapping: &Bound<'_, PyDict>, key: &str) -> PyResult<Option<String>> {
    match mapping.get_item(key)? {
        Some(value) => Ok(Some(value.extract()?)),
        None => Ok(None),
    }
}

/// The primitive topologies a graphics pipeline can assemble.
const GRAPHICS_TOPOLOGY_WIRE_NAMES: &[&str] = &[
    "line_list",
    "line_strip",
    "point_list",
    "triangle_fan",
    "triangle_list",
    "triangle_strip",
];

const GRAPHICS_POLYGON_MODE_WIRE_NAMES: &[&str] = &["fill", "line", "point"];

const GRAPHICS_CULL_MODE_WIRE_NAMES: &[&str] = &["back", "front", "front_and_back", "none"];

const GRAPHICS_FRONT_FACE_WIRE_NAMES: &[&str] = &["clockwise", "counter_clockwise"];

const GRAPHICS_DYNAMIC_STATE_WIRE_NAMES: &[&str] = &["none", "viewport_scissor"];

const DEPTH_COMPARE_OP_WIRE_NAMES: &[&str] = &[
    "always",
    "equal",
    "greater",
    "greater_or_equal",
    "less",
    "less_or_equal",
    "never",
    "not_equal",
];

/// The one depth format a depth target is acquired in, and so the one a
/// depth-tested pipeline declares.
const DEPTH_ATTACHMENT_FORMAT_WIRE_NAME: &str = "depth32_float";

/// The depth fields of a pipeline's wire document.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct DepthStateOnTheWire {
    pub(super) depth_stencil_enabled: bool,
    pub(super) depth_compare_op: &'static str,
    pub(super) depth_write: bool,
    pub(super) attachment_depth_format: Option<&'static str>,
}

/// The depth fields for `create_graphics_kernel(depth_test=, depth_write=)`.
///
/// No `depth_test` is a pipeline with no depth attachment; one is a compare op
/// against a `depth32_float` attachment every draw then names, writing depth
/// unless `depth_write` is false. `depth_write` alone describes a test that
/// is not there, so it is refused rather than ignored.
pub(super) fn depth_state_to_wire(
    depth_test: Option<&str>,
    depth_write: Option<bool>,
) -> PyResult<DepthStateOnTheWire> {
    match depth_test {
        None => {
            if depth_write.is_some() {
                return Err(PyValueError::new_err(
                    "depth_write says whether a depth-tested fragment writes its depth, and this \
                     kernel has no depth_test; pass depth_test too, such as \"less\"",
                ));
            }
            Ok(DepthStateOnTheWire {
                depth_stencil_enabled: false,
                depth_compare_op: "always",
                depth_write: false,
                attachment_depth_format: None,
            })
        }
        Some(compare_op) => Ok(DepthStateOnTheWire {
            depth_stencil_enabled: true,
            depth_compare_op: parse_wire_vocabulary_word(
                "depth test",
                compare_op,
                DEPTH_COMPARE_OP_WIRE_NAMES,
            )?,
            depth_write: depth_write.unwrap_or(true),
            attachment_depth_format: Some(DEPTH_ATTACHMENT_FORMAT_WIRE_NAME),
        }),
    }
}

const COLOR_BLEND_FACTOR_WIRE_NAMES: &[&str] = &[
    "constant_alpha",
    "constant_color",
    "dst_alpha",
    "dst_color",
    "one",
    "one_minus_constant_alpha",
    "one_minus_constant_color",
    "one_minus_dst_alpha",
    "one_minus_dst_color",
    "one_minus_src_alpha",
    "one_minus_src_color",
    "src_alpha",
    "src_alpha_saturate",
    "src_color",
    "zero",
];

const COLOR_BLEND_OP_WIRE_NAMES: &[&str] = &["add", "max", "min", "reverse_subtract", "subtract"];

/// The keys the `color_blend` argument accepts, each defaulting to the
/// conventional source-alpha-over blend when the mapping omits it.
const COLOR_BLEND_ARGUMENT_KEYS: &[&str] = &[
    "alpha_op",
    "color_op",
    "dst_alpha_factor",
    "dst_color_factor",
    "src_alpha_factor",
    "src_color_factor",
];

/// The color channels a draw writes, as the bitmask the wire carries.
fn color_write_channels_to_wire(channels: &str) -> PyResult<u32> {
    let mut mask = 0u32;
    for channel in channels.chars() {
        mask |= match channel {
            'r' => 1,
            'g' => 2,
            'b' => 4,
            'a' => 8,
            _ => {
                return Err(PyValueError::new_err(format!(
                    "unknown color channel {channel:?} in {channels:?}; a write mask names some \
                     of \"rgba\""
                )));
            }
        };
    }
    Ok(mask)
}

/// The fixed-function state and attachment formats `create_graphics_kernel` was
/// asked for.
pub(super) struct GraphicsPipelineStateArguments<'a, 'py> {
    pub(super) color_attachment_formats: &'a [String],
    pub(super) topology: &'a str,
    pub(super) polygon_mode: &'a str,
    pub(super) cull_mode: &'a str,
    pub(super) front_face: &'a str,
    pub(super) line_width: f32,
    pub(super) color_write_channels: &'a str,
    pub(super) color_blend: Option<&'a Bound<'py, PyDict>>,
    pub(super) dynamic_state: &'a str,
    pub(super) vertex_input: Option<&'a Bound<'py, PyAny>>,
    pub(super) depth_test: Option<&'a str>,
    pub(super) depth_write: Option<bool>,
}

/// Flatten the pipeline state into the one-level document the wire carries.
///
/// Every field is present because the wire is flat — JSON has no sum types —
/// and the flags decide which ones mean anything. `multisample_samples` is
/// pinned here rather than offered as an argument, because the host builds
/// single-sampled pipelines only, so a caller could only ever set it to a
/// shape that fails.
pub(super) fn graphics_pipeline_state_to_wire<'py>(
    python: Python<'py>,
    state: &GraphicsPipelineStateArguments<'_, '_>,
) -> PyResult<Bound<'py, PyDict>> {
    if let Some(color_blend) = state.color_blend {
        refuse_unaccepted_mapping_keys("color_blend", color_blend, COLOR_BLEND_ARGUMENT_KEYS)?;
    }
    let blend_word = |key: &str,
                      when_absent: &'static str,
                      vocabulary: &[&'static str]|
     -> PyResult<&'static str> {
        let Some(color_blend) = state.color_blend else {
            return Ok(when_absent);
        };
        match optional_string_in(color_blend, key)? {
            Some(spelled) => parse_wire_vocabulary_word(key, &spelled, vocabulary),
            None => Ok(when_absent),
        }
    };

    let color_formats = PyList::empty(python);
    for format in state.color_attachment_formats {
        color_formats.append(parse_texture_format_name(format)?)?;
    }

    let wire = PyDict::new(python);
    wire.set_item("attachment_color_formats", color_formats)?;
    wire.set_item(
        "topology",
        parse_wire_vocabulary_word("topology", state.topology, GRAPHICS_TOPOLOGY_WIRE_NAMES)?,
    )?;
    wire.set_item(
        "rasterization_polygon_mode",
        parse_wire_vocabulary_word(
            "polygon mode",
            state.polygon_mode,
            GRAPHICS_POLYGON_MODE_WIRE_NAMES,
        )?,
    )?;
    wire.set_item(
        "rasterization_cull_mode",
        parse_wire_vocabulary_word("cull mode", state.cull_mode, GRAPHICS_CULL_MODE_WIRE_NAMES)?,
    )?;
    wire.set_item(
        "rasterization_front_face",
        parse_wire_vocabulary_word(
            "front face",
            state.front_face,
            GRAPHICS_FRONT_FACE_WIRE_NAMES,
        )?,
    )?;
    wire.set_item("rasterization_line_width", state.line_width)?;
    wire.set_item("multisample_samples", 1u32)?;
    let (vertex_input_bindings, vertex_input_attributes) =
        vertex_input_to_wire(python, state.vertex_input)?;
    wire.set_item("vertex_input_bindings", vertex_input_bindings)?;
    wire.set_item("vertex_input_attributes", vertex_input_attributes)?;
    let depth = depth_state_to_wire(state.depth_test, state.depth_write)?;
    wire.set_item("depth_stencil_enabled", depth.depth_stencil_enabled)?;
    wire.set_item("depth_write", depth.depth_write)?;
    wire.set_item("depth_compare_op", depth.depth_compare_op)?;
    if let Some(format) = depth.attachment_depth_format {
        wire.set_item("attachment_depth_format", format)?;
    }
    wire.set_item(
        "color_write_mask",
        color_write_channels_to_wire(state.color_write_channels)?,
    )?;
    wire.set_item("color_blend_enabled", state.color_blend.is_some())?;
    wire.set_item(
        "color_blend_src_color_factor",
        blend_word(
            "src_color_factor",
            "src_alpha",
            COLOR_BLEND_FACTOR_WIRE_NAMES,
        )?,
    )?;
    wire.set_item(
        "color_blend_dst_color_factor",
        blend_word(
            "dst_color_factor",
            "one_minus_src_alpha",
            COLOR_BLEND_FACTOR_WIRE_NAMES,
        )?,
    )?;
    wire.set_item(
        "color_blend_color_op",
        blend_word("color_op", "add", COLOR_BLEND_OP_WIRE_NAMES)?,
    )?;
    wire.set_item(
        "color_blend_src_alpha_factor",
        blend_word("src_alpha_factor", "one", COLOR_BLEND_FACTOR_WIRE_NAMES)?,
    )?;
    wire.set_item(
        "color_blend_dst_alpha_factor",
        blend_word(
            "dst_alpha_factor",
            "one_minus_src_alpha",
            COLOR_BLEND_FACTOR_WIRE_NAMES,
        )?,
    )?;
    wire.set_item(
        "color_blend_alpha_op",
        blend_word("alpha_op", "add", COLOR_BLEND_OP_WIRE_NAMES)?,
    )?;
    wire.set_item(
        "dynamic_state",
        parse_wire_vocabulary_word(
            "dynamic state",
            state.dynamic_state,
            GRAPHICS_DYNAMIC_STATE_WIRE_NAMES,
        )?,
    )?;
    Ok(wire)
}

/// The kind the shaders declare `name` as.
///
/// An unknown name is refused here rather than sent — the round trip would
/// refuse it too, but the caller's own stack is where the mistake is.
fn reflected_kind_of_binding<'a>(
    reflected: &'a [ReflectedKernelBinding],
    name: &str,
) -> PyResult<&'a str> {
    reflected
        .iter()
        .find(|binding| binding.name == name)
        .map(|binding| binding.kind.as_str())
        .ok_or_else(|| {
            PyValueError::new_err(format!(
                "no binding named {name:?}; these shaders declare {}",
                reflected_binding_names(reflected)
                    .iter()
                    .map(|declared| format!("{declared:?}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
        })
}

/// Refuse a push-constant payload that is not the size the kernel declares.
///
/// The engine reconciles the declared size against reflection at construction,
/// so a kernel that exists agrees with its shaders and this check is the
/// shaders' own.
pub(super) fn require_declared_push_constant_size(
    declared_size: u32,
    supplied: &[u8],
) -> PyResult<()> {
    if supplied.len() != declared_size as usize {
        return Err(PyValueError::new_err(format!(
            "this kernel declares {declared_size} push-constant bytes but {} were supplied",
            supplied.len()
        )));
    }
    Ok(())
}

/// The op a run's bindings are sent in, which names the bound resource's wire
/// field and says whether a binding may be an array of textures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WireBindingsOf {
    /// A draw pass: the resource is named by its surface id under `resource`
    /// until its list's resources are numbered, and a binding the shaders
    /// declare as an array of textures, `Sampler2D textures[n]`, takes a list
    /// or tuple of textures, one per element in order, or a dict of textures
    /// by the element each fills, each sent as its own entry naming its
    /// `element`; the host refuses one past the array, and an element none
    /// fills reads element 0's.
    GraphicsDraw,
    /// A dispatch pass: the resource is named by its surface id under
    /// `resource` until its list's resources are numbered, and each binding
    /// takes one resource.
    Dispatch,
    /// A trace: the resource is its `target_id`, and each binding takes one
    /// resource.
    Trace,
}

impl WireBindingsOf {
    fn target_field_name(self) -> &'static str {
        match self {
            Self::GraphicsDraw | Self::Dispatch => "resource",
            Self::Trace => "target_id",
        }
    }
}

/// One wire binding entry: the bound resource under `target_field_name`, the
/// binding's name and kind, and the element of an array it fills, if any.
fn push_wire_binding(
    wire_bindings: &Bound<'_, PyList>,
    target_field_name: &str,
    target_id: String,
    name: &str,
    kind: &str,
    element: Option<usize>,
) -> PyResult<()> {
    let entry = PyDict::new(wire_bindings.py());
    entry.set_item(target_field_name, target_id)?;
    entry.set_item("name", name)?;
    entry.set_item("kind", kind)?;
    if let Some(element) = element {
        entry.set_item("element", element)?;
    }
    wire_bindings.append(entry)
}

/// Each element of an array binding that is filled, and what it is filled with.
pub(super) type ArrayBindingElements<'py> = Vec<(usize, Bound<'py, PyAny>)>;

/// Each element of the array `bound_to` fills binding `name` with and what it is filled with: a list's
/// or tuple's in order, a dict's by its keys; `None` where it is one resource.
pub(super) fn elements_of_an_array_binding<'py>(
    name: &str,
    bound_to: &Bound<'py, PyAny>,
) -> PyResult<Option<ArrayBindingElements<'py>>> {
    if let Ok(by_element) = bound_to.cast::<PyDict>() {
        return by_element
            .iter()
            .map(|(element, resource)| {
                let element = element.extract().map_err(|_| {
                    PyTypeError::new_err(format!(
                        "binding {name:?} was given a dict with the key {element}; its keys are \
                         the elements of the array it fills, counted from 0"
                    ))
                })?;
                Ok((element, resource))
            })
            .collect::<PyResult<_>>()
            .map(Some);
    }
    if !bound_to.is_instance_of::<PyList>() && !bound_to.is_instance_of::<pyo3::types::PyTuple>() {
        return Ok(None);
    }
    bound_to
        .try_iter()?
        .enumerate()
        .map(|(element, resource)| Ok((element, resource?)))
        .collect::<PyResult<_>>()
        .map(Some)
}

/// One run's bindings as the wire carries them, each resolved by the kind the
/// shaders declare it, in the shape `of` names. An `acceleration_structure`
/// binding resolves through its own registry rather than through a surface, so
/// it is the one kind that takes a different handle.
pub(super) fn supplied_kernel_bindings_to_wire<'py>(
    python: Python<'py>,
    reflected: &[ReflectedKernelBinding],
    supplied: &Bound<'py, PyDict>,
    of: WireBindingsOf,
) -> PyResult<Bound<'py, PyList>> {
    let wire_bindings = PyList::empty(python);
    let target_field_name = of.target_field_name();
    for (name, bound_to) in supplied.iter() {
        let name: String = name.extract()?;
        let kind = reflected_kind_of_binding(reflected, &name)?;
        // A draw fills a uniform buffer from its bytes, which
        // `uniform_buffer_fills_to_wire` carries.
        if of == WireBindingsOf::GraphicsDraw && kind == UNIFORM_BUFFER_BINDING_KIND_WIRE_NAME {
            continue;
        }
        if let Some(elements) = elements_of_an_array_binding(&name, &bound_to)? {
            if of != WireBindingsOf::GraphicsDraw {
                return Err(PyTypeError::new_err(format!(
                    "binding {name:?} was given an array of resources; this kernel binds one \
                     resource per binding, so pass the one resource"
                )));
            }
            for (element, texture) in elements {
                let target_id = bound_surface_id(&format!("{name}[{element}]"), &texture)?;
                push_wire_binding(
                    &wire_bindings,
                    target_field_name,
                    target_id,
                    &name,
                    kind,
                    Some(element),
                )?;
            }
            continue;
        }
        let target_id = if kind == ACCELERATION_STRUCTURE_BINDING_KIND_WIRE_NAME {
            bound_acceleration_structure_id(&name, &bound_to)?
        } else if let Ok(buffer) = bound_to.cast::<PythonGeometryBuffer>() {
            buffer.get().surface_id_bound_as(&name, kind)?
        } else {
            bound_surface_id(&name, &bound_to)?
        };
        push_wire_binding(
            &wire_bindings,
            target_field_name,
            target_id,
            &name,
            kind,
            None,
        )?;
    }
    Ok(wire_bindings)
}

/// The bytes a draw fills each uniform buffer in `supplied` with, laid out as
/// the shaders lay it out: `bytes` or a `bytearray`.
pub(super) fn uniform_buffer_fills_to_wire(
    reflected: &[ReflectedKernelBinding],
    supplied: &Bound<'_, PyDict>,
) -> PyResult<Vec<HelperProcessUniformBufferFill>> {
    let mut fills = Vec::new();
    for (name, bound_to) in supplied.iter() {
        let name: String = name.extract()?;
        if reflected_kind_of_binding(reflected, &name)? != UNIFORM_BUFFER_BINDING_KIND_WIRE_NAME {
            continue;
        }
        let bytes_hex = if let Ok(bytes) = bound_to.cast::<pyo3::types::PyBytes>() {
            encode_lowercase_hex(bytes.as_bytes())
        } else if let Ok(bytes) = bound_to.cast::<pyo3::types::PyByteArray>() {
            encode_lowercase_hex(&bytes.to_vec())
        } else {
            return Err(PyTypeError::new_err(format!(
                "binding {name:?} is a uniform buffer; pass the bytes it holds, laid out as the \
                 shaders lay it out, such as `struct.pack(...)`"
            )));
        };
        fills.push(HelperProcessUniformBufferFill { name, bytes_hex });
    }
    Ok(fills)
}

fn bound_acceleration_structure_id(name: &str, bound_to: &Bound<'_, PyAny>) -> PyResult<String> {
    let structure = bound_to
        .extract::<PyRef<'_, PythonAccelerationStructureHandle>>()
        .map_err(|_| {
            PyTypeError::new_err(format!(
                "binding {name:?} is an acceleration_structure; bind the handle `build_tlas` \
                 returned"
            ))
        })?;
    if !structure.is_top_level {
        return Err(PyValueError::new_err(format!(
            "binding {name:?} was given a bottom-level structure; rays are traced through the top-level \
             one `build_tlas` returned, which is what holds the instances"
        )));
    }
    Ok(structure.acceleration_structure_id.clone())
}

/// What a caller can get wrong building a graphics or ray-tracing kernel,
/// refused before anything is sent.
///
/// Each of these travels as a plain field of a `#[serde(deny_unknown_fields)]`
/// escalate document, so a mistake the wheel forwards comes back as a parse
/// failure naming a wire field the author never wrote. Provable with no GPU:
/// nothing here reaches the exchange client.
#[cfg(test)]
mod kernel_argument_tests;
mod kernel_samplers;
mod ray_tracing_arguments;

pub(super) use kernel_samplers::kernel_samplers_to_wire;
#[cfg(test)]
use ray_tracing_arguments::IDENTITY_TLAS_INSTANCE_TRANSFORM;
pub(super) use ray_tracing_arguments::{
    ray_tracing_shader_groups_to_wire, ray_tracing_stages_to_wire, tlas_instances_to_wire,
};

const VERTEX_INPUT_BINDING_KEYS: &[&str] = &["attributes", "input_rate", "stride"];
const VERTEX_INPUT_ATTRIBUTE_KEYS: &[&str] = &["format", "location", "offset"];
const VERTEX_INPUT_RATE_WIRE_NAMES: &[&str] = &["instance", "vertex"];
const VERTEX_ATTRIBUTE_FORMAT_WIRE_NAMES: &[&str] = &[
    "r32_float",
    "r32_sint",
    "r32_uint",
    "rg32_float",
    "rg32_sint",
    "rg32_uint",
    "rgb32_float",
    "rgb32_sint",
    "rgb32_uint",
    "rgba32_float",
    "rgba32_sint",
    "rgba32_uint",
    "rgba8_snorm",
    "rgba8_unorm",
];

/// The wire's two flat vertex-input arrays for `create_graphics_kernel`'s
/// `vertex_input`: one mapping per vertex buffer a draw binds, in binding
/// order, each `{"stride": …, "attributes": [{"location": …, "format": …,
/// "offset": …}, …], "input_rate": "vertex" | "instance"}`. `None` is a
/// vertex stage that makes its own positions.
fn vertex_input_to_wire<'py>(
    python: Python<'py>,
    vertex_input: Option<&Bound<'py, PyAny>>,
) -> PyResult<(Bound<'py, PyList>, Bound<'py, PyList>)> {
    let wire_bindings = PyList::empty(python);
    let wire_attributes = PyList::empty(python);
    let Some(vertex_input) = vertex_input else {
        return Ok((wire_bindings, wire_attributes));
    };
    for (binding, declared) in vertex_input.try_iter()?.enumerate() {
        let declared = declared?;
        let label = format!("vertex_input[{binding}]");
        let declared = declared.cast::<PyDict>().map_err(|_| {
            PyTypeError::new_err(format!(
                "{label} must be a mapping of `stride`, `attributes` and optionally `input_rate`"
            ))
        })?;
        refuse_unaccepted_mapping_keys(&label, declared, VERTEX_INPUT_BINDING_KEYS)?;
        let stride = optional_u32_in(declared, "stride")?.ok_or_else(|| {
            PyValueError::new_err(format!(
                "{label} names no `stride`, the bytes from one vertex to the next"
            ))
        })?;
        let input_rate = match optional_string_in(declared, "input_rate")? {
            Some(spelled) => {
                parse_wire_vocabulary_word("input rate", &spelled, VERTEX_INPUT_RATE_WIRE_NAMES)?
            }
            None => "vertex",
        };
        let wire_binding = PyDict::new(python);
        wire_binding.set_item("binding", binding)?;
        wire_binding.set_item("stride", stride)?;
        wire_binding.set_item("input_rate", input_rate)?;
        wire_bindings.append(wire_binding)?;

        let attributes = declared.get_item("attributes")?.ok_or_else(|| {
            PyValueError::new_err(format!(
                "{label} names no `attributes`, the inputs the vertex stage reads from it"
            ))
        })?;
        for (position, attribute) in attributes.try_iter()?.enumerate() {
            let attribute = attribute?;
            let attribute_label = format!("{label}.attributes[{position}]");
            let attribute = attribute.cast::<PyDict>().map_err(|_| {
                PyTypeError::new_err(format!(
                    "{attribute_label} must be a mapping of `location`, `format` and optionally \
                     `offset`"
                ))
            })?;
            refuse_unaccepted_mapping_keys(
                &attribute_label,
                attribute,
                VERTEX_INPUT_ATTRIBUTE_KEYS,
            )?;
            let location = optional_u32_in(attribute, "location")?.ok_or_else(|| {
                PyValueError::new_err(format!("{attribute_label} names no `location`"))
            })?;
            let format = optional_string_in(attribute, "format")?.ok_or_else(|| {
                PyValueError::new_err(format!("{attribute_label} names no `format`"))
            })?;
            let wire_attribute = PyDict::new(python);
            wire_attribute.set_item("binding", binding)?;
            wire_attribute.set_item("location", location)?;
            wire_attribute.set_item(
                "format",
                parse_wire_vocabulary_word(
                    "vertex attribute format",
                    &format,
                    VERTEX_ATTRIBUTE_FORMAT_WIRE_NAMES,
                )?,
            )?;
            wire_attribute
                .set_item("offset", optional_u32_in(attribute, "offset")?.unwrap_or(0))?;
            wire_attributes.append(wire_attribute)?;
        }
    }
    Ok((wire_bindings, wire_attributes))
}

const GEOMETRY_BUFFER_USAGE_WIRE_NAMES: &[&str] =
    &["acceleration_structure_input", "index", "storage", "vertex"];

/// The wire spelling of each usage `create_geometry_buffer` was given, each once.
pub(super) fn geometry_buffer_usage_to_wire(usage: &[String]) -> PyResult<Vec<&'static str>> {
    let mut wire = Vec::with_capacity(usage.len());
    for spelled in usage {
        let word = parse_wire_vocabulary_word(
            "geometry buffer usage",
            spelled,
            GEOMETRY_BUFFER_USAGE_WIRE_NAMES,
        )?;
        if !wire.contains(&word) {
            wire.push(word);
        }
    }
    if wire.is_empty() {
        return Err(PyValueError::new_err(
            "usage is empty; a geometry buffer is some of \"vertex\", \"index\", \"storage\" \
             and \"acceleration_structure_input\"",
        ));
    }
    Ok(wire)
}

const INDEX_TYPE_WIRE_NAMES: &[&str] = &["uint16", "uint32"];

/// The wire spelling of an index type and how many bytes one index takes.
pub(super) fn index_type_to_wire(index_type: &str) -> PyResult<(&'static str, u64)> {
    let word = parse_wire_vocabulary_word("index type", index_type, INDEX_TYPE_WIRE_NAMES)?;
    Ok((word, if word == "uint16" { 2 } else { 4 }))
}
