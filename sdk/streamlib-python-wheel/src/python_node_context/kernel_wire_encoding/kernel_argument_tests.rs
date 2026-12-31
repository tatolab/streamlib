// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

fn wire_entries<'py>(wire: &Bound<'py, PyList>) -> Vec<Bound<'py, PyAny>> {
    wire.iter().collect()
}

fn wire_text(entry: &Bound<'_, PyAny>, field: &str) -> String {
    entry.get_item(field).unwrap().extract().unwrap()
}

fn wire_number(entry: &Bound<'_, PyAny>, field: &str) -> u32 {
    entry.get_item(field).unwrap().extract().unwrap()
}

fn bottom_level_structure(python: Python<'_>) -> Py<PythonAccelerationStructureHandle> {
    Py::new(
        python,
        PythonAccelerationStructureHandle {
            acceleration_structure_id: "blas-under-test".to_string(),
            is_top_level: false,
            structure_label: "floor".to_string(),
            placed_held: std::sync::Mutex::new(None),
            helper_process_exchange_client: None,
        },
    )
    .unwrap()
}

/// A declaration asserts the kind; naming stages is optional, and naming
/// none of them asserts nothing so reflection stands.
#[test]
fn a_binding_declaration_carries_the_stages_it_names_and_no_others() {
    Python::initialize();
    Python::attach(|python| {
        let declared = PyDict::new(python);
        declared
            .set_item("scene_texture", "sampled_texture")
            .unwrap();
        declared
            .set_item(
                "output_image",
                ("storage_image", vec!["vertex", "fragment"]),
            )
            .unwrap();

        let wire = declared_staged_kernel_bindings_to_wire(
            python,
            Some(&declared),
            "graphics binding kind",
            GRAPHICS_BINDING_KIND_WIRE_NAMES,
            "graphics stage",
            GRAPHICS_SHADER_STAGE_WIRE_BITS,
        )
        .unwrap();

        let entries = wire_entries(&wire);
        assert_eq!(wire_text(&entries[0], "name"), "scene_texture");
        assert_eq!(wire_text(&entries[0], "kind"), "sampled_texture");
        assert_eq!(
            wire_number(&entries[0], "stages"),
            0,
            "a declaration that names no stage must assert nothing about stages"
        );
        assert_eq!(wire_number(&entries[1], "stages"), 0b11);
    });
}

#[test]
fn a_binding_kind_the_pipeline_does_not_have_is_refused_naming_the_set() {
    Python::initialize();
    Python::attach(|python| {
        let declared = PyDict::new(python);
        declared.set_item("scene_texture", "sampled_image").unwrap();
        let refusal = declared_staged_kernel_bindings_to_wire(
            python,
            Some(&declared),
            "graphics binding kind",
            GRAPHICS_BINDING_KIND_WIRE_NAMES,
            "graphics stage",
            GRAPHICS_SHADER_STAGE_WIRE_BITS,
        )
        .expect_err("a graphics pipeline has no samplerless-texture descriptor");
        let refusal = refusal.to_string();
        assert!(refusal.contains("sampled_image"), "{refusal}");
        assert!(refusal.contains("sampled_texture"), "{refusal}");
    });
}

#[test]
fn a_stage_no_graphics_pipeline_runs_is_refused() {
    Python::initialize();
    Python::attach(|python| {
        let declared = PyDict::new(python);
        declared
            .set_item("output_image", ("storage_image", vec!["ray_gen"]))
            .unwrap();
        let refusal = declared_staged_kernel_bindings_to_wire(
            python,
            Some(&declared),
            "graphics binding kind",
            GRAPHICS_BINDING_KIND_WIRE_NAMES,
            "graphics stage",
            GRAPHICS_SHADER_STAGE_WIRE_BITS,
        )
        .expect_err("a graphics binding cannot be read from a ray-generation stage");
        assert!(refusal.to_string().contains("ray_gen"), "{refusal}");
    });
}

/// The wire has no way to omit a stage index, so a group that names none
/// carries the sentinel — which is the wheel's job, not the author's.
#[test]
fn a_shader_group_fills_the_stages_it_does_not_name_with_the_sentinel() {
    Python::initialize();
    Python::attach(|python| {
        let hit_group = PyDict::new(python);
        hit_group.set_item("kind", "triangles_hit").unwrap();
        hit_group.set_item("closest_hit_stage", 1u32).unwrap();
        let groups = PyList::new(python, [hit_group]).unwrap();

        let wire = ray_tracing_shader_groups_to_wire(python, groups.as_any(), 2).unwrap();
        let entries = wire_entries(&wire);
        assert_eq!(wire_number(&entries[0], "closest_hit_stage"), 1);
        assert_eq!(
            wire_number(&entries[0], "any_hit_stage"),
            RAY_TRACING_STAGE_INDEX_NONE
        );
        assert_eq!(
            wire_number(&entries[0], "general_stage"),
            RAY_TRACING_STAGE_INDEX_NONE
        );
    });
}

#[test]
fn a_shader_group_naming_a_module_that_was_not_supplied_is_refused() {
    Python::initialize();
    Python::attach(|python| {
        let group = PyDict::new(python);
        group.set_item("kind", "general").unwrap();
        group.set_item("general_stage", 4u32).unwrap();
        let groups = PyList::new(python, [group]).unwrap();

        let refusal = ray_tracing_shader_groups_to_wire(python, groups.as_any(), 2)
            .expect_err("a group cannot point past the modules it was built from");
        assert!(refusal.to_string().contains("general_stage 4"), "{refusal}");
    });
}

#[test]
fn a_general_shader_group_that_names_no_module_is_refused() {
    Python::initialize();
    Python::attach(|python| {
        let group = PyDict::new(python);
        group.set_item("kind", "general").unwrap();
        let groups = PyList::new(python, [group]).unwrap();

        let refusal = ray_tracing_shader_groups_to_wire(python, groups.as_any(), 2)
            .expect_err("a general group is the module it points at");
        assert!(refusal.to_string().contains("general_stage"), "{refusal}");
    });
}

#[test]
fn a_misspelled_group_key_is_refused_rather_than_silently_dropped() {
    Python::initialize();
    Python::attach(|python| {
        let group = PyDict::new(python);
        group.set_item("kind", "general").unwrap();
        group.set_item("general_stag", 0u32).unwrap();
        let groups = PyList::new(python, [group]).unwrap();

        let refusal = ray_tracing_shader_groups_to_wire(python, groups.as_any(), 1)
            .expect_err("a misspelled key would otherwise read as an absent one");
        assert!(refusal.to_string().contains("general_stag"), "{refusal}");
    });
}

/// An instance that names only its structure sits at the origin, visible
/// to every cull mask — the placement a caller means by saying nothing.
#[test]
fn a_tlas_instance_that_names_only_its_structure_gets_the_conventional_placement() {
    Python::initialize();
    Python::attach(|python| {
        let instance = PyDict::new(python);
        instance
            .set_item("blas", bottom_level_structure(python))
            .unwrap();
        let instances = PyList::new(python, [instance]).unwrap();

        let wire = tlas_instances_to_wire(python, instances.as_any()).unwrap();
        let entries = wire_entries(&wire);
        assert_eq!(wire_text(&entries[0], "blas_id"), "blas-under-test");
        assert_eq!(wire_number(&entries[0], "mask"), 0xff);
        assert_eq!(wire_number(&entries[0], "custom_index"), 0);
        assert_eq!(wire_number(&entries[0], "flags"), 0);
        let transform: Vec<f32> = entries[0].get_item("transform").unwrap().extract().unwrap();
        assert_eq!(transform, IDENTITY_TLAS_INSTANCE_TRANSFORM.to_vec());
    });
}

#[test]
fn a_tlas_instance_transform_that_is_not_a_three_by_four_affine_is_refused() {
    Python::initialize();
    Python::attach(|python| {
        let instance = PyDict::new(python);
        instance
            .set_item("blas", bottom_level_structure(python))
            .unwrap();
        instance.set_item("transform", vec![1.0f32; 16]).unwrap();
        let instances = PyList::new(python, [instance]).unwrap();

        let refusal = tlas_instances_to_wire(python, instances.as_any())
            .expect_err("a 4×4 transform is not what VkTransformMatrixKHR carries");
        assert!(refusal.to_string().contains("16 floats"), "{refusal}");
    });
}

/// The host masks the high byte off a custom index without saying so, so a
/// value that would arrive truncated is refused where it was written.
#[test]
fn a_tlas_instance_custom_index_wider_than_its_24_bits_is_refused() {
    Python::initialize();
    Python::attach(|python| {
        let instance = PyDict::new(python);
        instance
            .set_item("blas", bottom_level_structure(python))
            .unwrap();
        instance.set_item("custom_index", 0x0100_0000u32).unwrap();
        let instances = PyList::new(python, [instance]).unwrap();

        let refusal = tlas_instances_to_wire(python, instances.as_any())
            .expect_err("a 25-bit custom index cannot reach a hit shader intact");
        assert!(refusal.to_string().contains("truncated"), "{refusal}");
    });
}

#[test]
fn a_tlas_instance_naming_a_top_level_structure_is_refused() {
    Python::initialize();
    Python::attach(|python| {
        let top_level = Py::new(
            python,
            PythonAccelerationStructureHandle {
                acceleration_structure_id: "tlas-under-test".to_string(),
                is_top_level: true,
                structure_label: "scene".to_string(),
                placed_held: std::sync::Mutex::new(None),
                helper_process_exchange_client: None,
            },
        )
        .unwrap();
        let instance = PyDict::new(python);
        instance.set_item("blas", top_level).unwrap();
        let instances = PyList::new(python, [instance]).unwrap();

        let refusal = tlas_instances_to_wire(python, instances.as_any())
            .expect_err("a scene cannot instance itself");
        assert!(refusal.to_string().contains("top-level"), "{refusal}");
    });
}

/// The other half of the same rule: a trace binds the top-level structure,
/// and the bottom-level one it was built from is not a scene.
#[test]
fn binding_a_bottom_level_structure_at_a_trace_is_refused() {
    Python::initialize();
    Python::attach(|python| {
        let bottom_level = bottom_level_structure(python);
        let refusal = bound_acceleration_structure_id("scene", bottom_level.bind(python).as_any())
            .expect_err("a trace binds the structure `build_tlas` returned");
        assert!(refusal.to_string().contains("bottom-level"), "{refusal}");
    });
}

#[test]
fn a_color_write_mask_names_its_channels() {
    Python::initialize();
    assert_eq!(color_write_channels_to_wire("rgba").unwrap(), 0b1111);
    assert_eq!(color_write_channels_to_wire("rg").unwrap(), 0b0011);
    assert_eq!(color_write_channels_to_wire("").unwrap(), 0);
    let refusal = color_write_channels_to_wire("rgbx")
        .expect_err("a color write mask names only rgba channels");
    assert!(refusal.to_string().contains('x'), "{refusal}");
}

/// One mapping per vertex buffer becomes a wire binding numbered by position,
/// and each of its attributes a wire attribute reading that binding.
#[test]
fn a_vertex_input_numbers_its_bindings_by_position_and_names_each_attributes_binding() {
    Python::initialize();
    Python::attach(|python| {
        let declared = python
            .eval(
                c"[{'stride': 24, 'attributes': [{'location': 0, 'format': 'rg32_float'}, \
                   {'location': 1, 'format': 'rgba32_float', 'offset': 8}]}, \
                   {'stride': 4, 'input_rate': 'instance', \
                   'attributes': [{'location': 2, 'format': 'rgba8_unorm'}]}]",
                None,
                None,
            )
            .unwrap();
        let (bindings, attributes) = vertex_input_to_wire(python, Some(&declared)).unwrap();

        let bindings = wire_entries(&bindings);
        assert_eq!(bindings.len(), 2);
        assert_eq!(wire_number(&bindings[0], "binding"), 0);
        assert_eq!(wire_number(&bindings[0], "stride"), 24);
        assert_eq!(wire_text(&bindings[0], "input_rate"), "vertex");
        assert_eq!(wire_number(&bindings[1], "binding"), 1);
        assert_eq!(wire_text(&bindings[1], "input_rate"), "instance");

        let attributes = wire_entries(&attributes);
        assert_eq!(attributes.len(), 3);
        assert_eq!(
            wire_number(&attributes[0], "offset"),
            0,
            "offset defaults to 0"
        );
        assert_eq!(wire_number(&attributes[1], "offset"), 8);
        assert_eq!(wire_text(&attributes[1], "format"), "rgba32_float");
        assert_eq!(wire_number(&attributes[2], "binding"), 1);
        assert_eq!(wire_number(&attributes[2], "location"), 2);
    });
}

#[test]
fn a_vertex_input_missing_its_stride_or_naming_an_unknown_format_or_key_is_refused() {
    Python::initialize();
    Python::attach(|python| {
        for (spelled, named) in [
            (c"[{'attributes': []}]", "stride"),
            (
                c"[{'stride': 8, 'attributes': [{'location': 0, 'format': 'rg16_float'}]}]",
                "rg16_float",
            ),
            (
                c"[{'stride': 8, 'attributes': [], 'step': 'vertex'}]",
                "step",
            ),
            (c"[{'stride': 8}]", "attributes"),
        ] {
            let declared = python.eval(spelled, None, None).unwrap();
            let refusal = vertex_input_to_wire(python, Some(&declared))
                .expect_err("the vertex input is malformed")
                .to_string();
            assert!(refusal.contains(named), "{refusal}");
        }
    });
}

#[test]
fn geometry_buffer_usage_and_index_types_are_spelled_as_the_wire_spells_them() {
    assert_eq!(
        geometry_buffer_usage_to_wire(&[
            "vertex".to_string(),
            "storage".to_string(),
            "vertex".to_string()
        ])
        .unwrap(),
        vec!["vertex", "storage"],
        "a usage named twice is carried once"
    );
    Python::initialize();
    Python::attach(|_| {
        let refusal = geometry_buffer_usage_to_wire(&[]).unwrap_err().to_string();
        assert!(refusal.contains("usage is empty"), "{refusal}");
        let refusal = geometry_buffer_usage_to_wire(&["uniform".to_string()])
            .unwrap_err()
            .to_string();
        assert!(
            refusal.contains("uniform") && refusal.contains("vertex"),
            "{refusal}"
        );
        let refusal = index_type_to_wire("uint8").unwrap_err().to_string();
        assert!(
            refusal.contains("uint8") && refusal.contains("uint16"),
            "{refusal}"
        );
    });
    assert_eq!(index_type_to_wire("uint16").unwrap(), ("uint16", 2));
    assert_eq!(index_type_to_wire("uint32").unwrap(), ("uint32", 4));
}

#[test]
fn a_depth_test_carries_its_compare_op_against_a_depth32_float_attachment() {
    assert_eq!(
        depth_state_to_wire(None, None).unwrap(),
        DepthStateOnTheWire {
            depth_stencil_enabled: false,
            depth_compare_op: "always",
            depth_write: false,
            attachment_depth_format: None,
        },
        "no depth_test is a pipeline with no depth attachment"
    );
    assert_eq!(
        depth_state_to_wire(Some("less"), None).unwrap(),
        DepthStateOnTheWire {
            depth_stencil_enabled: true,
            depth_compare_op: "less",
            depth_write: true,
            attachment_depth_format: Some("depth32_float"),
        },
        "a depth test writes depth unless told not to"
    );
    assert!(
        !depth_state_to_wire(Some("greater_or_equal"), Some(false))
            .unwrap()
            .depth_write
    );
    Python::initialize();
    Python::attach(|_| {
        let refusal = depth_state_to_wire(None, Some(true))
            .unwrap_err()
            .to_string();
        assert!(refusal.contains("no depth_test"), "{refusal}");
        let refusal = depth_state_to_wire(Some("nearer"), None)
            .unwrap_err()
            .to_string();
        assert!(
            refusal.contains("nearer") && refusal.contains("less_or_equal"),
            "{refusal}"
        );
    });
}

/// A sampler names only what it changes; the rest is the trilinear default,
/// so the wire never carries an absent field the host would refuse.
#[test]
fn a_sampler_that_names_only_its_anisotropy_takes_the_trilinear_defaults() {
    Python::initialize();
    Python::attach(|python| {
        let floor = PyDict::new(python);
        floor.set_item("anisotropy", 16).unwrap();
        floor.set_item("address", "repeat").unwrap();
        let samplers = PyDict::new(python);
        samplers.set_item("floor_texture", floor).unwrap();

        let wire = kernel_samplers_to_wire(python, Some(&samplers)).unwrap();

        let entries = wire_entries(&wire);
        assert_eq!(entries.len(), 1);
        assert_eq!(wire_text(&entries[0], "name"), "floor_texture");
        assert_eq!(wire_text(&entries[0], "address"), "repeat");
        assert_eq!(wire_number(&entries[0], "anisotropy"), 16);
        assert_eq!(wire_text(&entries[0], "filter"), "linear");
        assert_eq!(wire_text(&entries[0], "mipmap"), "linear");
        assert!(
            kernel_samplers_to_wire(python, None).unwrap().is_empty(),
            "no samplers argument must send no sampler choices"
        );
    });
}

#[test]
fn a_sampler_with_an_unknown_key_or_spelling_is_refused_naming_what_it_accepts() {
    Python::initialize();
    Python::attach(|python| {
        let misspelled_key = PyDict::new(python);
        misspelled_key.set_item("anisotrophy", 16).unwrap();
        let samplers = PyDict::new(python);
        samplers.set_item("floor_texture", misspelled_key).unwrap();
        let refusal = kernel_samplers_to_wire(python, Some(&samplers))
            .unwrap_err()
            .to_string();
        assert!(
            refusal.contains("\"anisotrophy\"") && refusal.contains("anisotropy, filter"),
            "{refusal}"
        );

        let unknown_mipmap = PyDict::new(python);
        unknown_mipmap.set_item("mipmap", "trilinear").unwrap();
        samplers.set_item("floor_texture", unknown_mipmap).unwrap();
        let refusal = kernel_samplers_to_wire(python, Some(&samplers))
            .unwrap_err()
            .to_string();
        assert!(
            refusal.contains("\"trilinear\"") && refusal.contains("base_level_only"),
            "{refusal}"
        );
    });
}

fn reflected_texture_array_and_records() -> Vec<ReflectedKernelBinding> {
    vec![
        ReflectedKernelBinding {
            name: "records".to_string(),
            kind: "sampled_texture".to_string(),
        },
        ReflectedKernelBinding {
            name: "images".to_string(),
            kind: "sampled_texture".to_string(),
        },
    ]
}

/// A list or a tuple given to a draw's binding is one wire entry per element,
/// each naming its element in order; a single resource names none.
#[test]
fn a_list_or_tuple_given_to_a_draw_binding_is_one_entry_per_element_in_order() {
    Python::initialize();
    Python::attach(|python| {
        for elements in [
            PyList::new(python, ["surface-a", "surface-b", "surface-c"])
                .unwrap()
                .into_any(),
            pyo3::types::PyTuple::new(python, ["surface-a", "surface-b", "surface-c"])
                .unwrap()
                .into_any(),
        ] {
            let supplied = PyDict::new(python);
            supplied.set_item("records", "surface-records").unwrap();
            supplied.set_item("images", elements).unwrap();
            let wire = supplied_kernel_bindings_to_wire(
                python,
                &reflected_texture_array_and_records(),
                &supplied,
                WireBindingsOf::GraphicsDraw,
            )
            .unwrap();
            let entries = wire_entries(&wire);
            assert_eq!(entries.len(), 4);
            assert_eq!(wire_text(&entries[0], "resource"), "surface-records");
            assert!(
                entries[0].get_item("element").is_err(),
                "one resource names no element"
            );
            for (element, entry) in entries[1..].iter().enumerate() {
                assert_eq!(wire_text(entry, "name"), "images");
                assert_eq!(wire_text(entry, "kind"), "sampled_texture");
                assert_eq!(wire_number(entry, "element"), element as u32);
                assert_eq!(
                    wire_text(entry, "resource"),
                    ["surface-a", "surface-b", "surface-c"][element]
                );
            }
        }
    });
}

/// A dict given to a draw's binding is one wire entry per element it names, so
/// a draw sends only the textures it reads of a long array; a key that is no
/// element is refused, naming the binding.
#[test]
fn a_dict_given_to_a_draw_binding_is_one_entry_per_element_it_names() {
    Python::initialize();
    Python::attach(|python| {
        let to_wire = |elements: &Bound<'_, PyDict>| {
            let supplied = PyDict::new(python);
            supplied.set_item("images", elements).unwrap();
            supplied_kernel_bindings_to_wire(
                python,
                &reflected_texture_array_and_records(),
                &supplied,
                WireBindingsOf::GraphicsDraw,
            )
        };
        let elements = PyDict::new(python);
        elements.set_item(0, "surface-a").unwrap();
        elements.set_item(441, "surface-b").unwrap();
        let entries = wire_entries(&to_wire(&elements).unwrap());
        let sent: Vec<_> = entries
            .iter()
            .map(|entry| (wire_number(entry, "element"), wire_text(entry, "resource")))
            .collect();
        assert_eq!(
            sent,
            [(0, "surface-a".to_string()), (441, "surface-b".to_string())]
        );

        elements.set_item(-1, "surface-c").unwrap();
        let refusal = to_wire(&elements).unwrap_err().to_string();
        assert!(
            refusal.contains("images") && refusal.contains("-1"),
            "{refusal}"
        );
    });
}

/// A dispatch or a trace binds one resource per binding, so a list is refused
/// before anything is sent.
#[test]
fn a_list_given_to_a_dispatch_binding_is_refused() {
    Python::initialize();
    Python::attach(|python| {
        let supplied = PyDict::new(python);
        supplied
            .set_item("images", PyList::new(python, ["surface-a"]).unwrap())
            .unwrap();
        let refusal = supplied_kernel_bindings_to_wire(
            python,
            &reflected_texture_array_and_records(),
            &supplied,
            WireBindingsOf::Trace,
        )
        .unwrap_err()
        .to_string();
        assert!(
            refusal.contains("was given an array of resources"),
            "{refusal}"
        );
    });
}
