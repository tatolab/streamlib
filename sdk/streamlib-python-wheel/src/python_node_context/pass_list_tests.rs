// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A pass list against a parent that records each op it is sent: one
//! `declare_frame_program` op for the list's passes in call order, every
//! surface named once in its resources, and nothing sent for a list left by
//! a raise, an empty list, or a pass the list refuses.

use std::ffi::CString;
use std::sync::Arc;

use pyo3::prelude::*;
use pyo3::types::PyDict;

use super::kernels::{PythonGraphicsKernel, ReflectedKernelBinding};
use super::pass_list::PythonPassList;
use crate::python_helper_process_pixel_exchange::HelperProcessGpuExchangeClient;
#[cfg(target_os = "linux")]
use crate::python_helper_process_pixel_exchange::SurfaceHandedOutAsARawHandle;

/// The surface a stand-in export hands out, by the id it is called with.
#[cfg(target_os = "linux")]
type SurfaceHandedOutAsARawHandleOf =
    for<'surface> fn(&'surface str) -> SurfaceHandedOutAsARawHandle<'surface>;

/// The parent as the helper's exchange client reaches it: each op recorded and
/// answered.
const STAND_IN_PARENT: &str = r#"
sent = []
reply_times = {}
# Each refusal the bridge raises for the next request, as it raises the parent's.
refusals = []

def escalate_request_to_parent(op):
    sent.append(op)
    if refusals:
        raise RuntimeError(refusals.pop(0))
    return {"result": "ok", "request_id": op.get("request_id", ""), **reply_times}

def release_to_parent_without_waiting(release_op):
    pass

def draw_into(frame, kernel, target):
    frame.draw(
        kernel,
        bindings={"source_image": "source"},
        color_targets=[target],
        extent=(64, 64),
        vertex_count=3,
    )

def surfaces_of(op):
    return [resource["surface_id"] for resource in op["resources"]]

def surface_named(op, resource):
    return op["resources"][resource]["surface_id"]

def draws_of(op):
    return [one_pass for one_pass in op["passes"] if one_pass["kind"] == "draw"]

def color_targets_of(op, draw):
    return [surface_named(op, target["resource"]) for target in draw["color_targets"]]
"#;

/// Run `source` with the stand-in parent's names, `first` and `second`, two
/// graphics kernels sampling `source_image`, `lit`, which also fills a uniform
/// buffer `values`, and `new_batch()`, which makes a
/// fresh batch on the same exchange client, in its globals.
fn run_against_a_stand_in_parent(source: &str) {
    Python::initialize();
    Python::attach(|python| {
        let globals = PyDict::new(python);
        python
            .run(
                &CString::new(STAND_IN_PARENT).unwrap(),
                Some(&globals),
                None,
            )
            .unwrap();
        let exchange_client = Arc::new(HelperProcessGpuExchangeClient::new(
            globals
                .get_item("escalate_request_to_parent")
                .unwrap()
                .unwrap()
                .unbind(),
            globals
                .get_item("release_to_parent_without_waiting")
                .unwrap()
                .unwrap()
                .unbind(),
            "/nonexistent/surface-share-of-a-test",
            Ok([0; 16]),
            "helper:pass-list-test".to_string(),
        ));
        for name in ["first", "second"] {
            let kernel = Bound::new(
                python,
                PythonGraphicsKernel {
                    kernel_id: format!("kernel-{name}"),
                    push_constant_size: 0,
                    reflected_binding_kinds: vec![ReflectedKernelBinding {
                        name: "source_image".to_string(),
                        kind: "sampled_texture".to_string(),
                    }],
                    helper_process_exchange_client: Arc::clone(&exchange_client),
                },
            )
            .unwrap();
            globals.set_item(name, kernel).unwrap();
        }
        // `lit` also keeps its values in a uniform buffer.
        let lit = Bound::new(
            python,
            PythonGraphicsKernel {
                kernel_id: "kernel-lit".to_string(),
                push_constant_size: 0,
                reflected_binding_kinds: vec![
                    ReflectedKernelBinding {
                        name: "source_image".to_string(),
                        kind: "sampled_texture".to_string(),
                    },
                    ReflectedKernelBinding {
                        name: "values".to_string(),
                        kind: "uniform_buffer".to_string(),
                    },
                ],
                helper_process_exchange_client: Arc::clone(&exchange_client),
            },
        )
        .unwrap();
        globals.set_item("lit", lit).unwrap();
        // A texture's or a pixel buffer's raw handle, handed out once the
        // engine ordered its export: what it answers is the length of `sent`
        // as the handle went out, so the test can tell the order the parent
        // was sent first.
        #[cfg(target_os = "linux")]
        {
            let sent = globals.get_item("sent").unwrap().unwrap().unbind();
            let exports: [(&str, SurfaceHandedOutAsARawHandleOf); 2] = [
                ("export_a_raw_handle_of_a_texture", |surface_id| {
                    SurfaceHandedOutAsARawHandle::Texture(surface_id)
                }),
                ("export_a_raw_handle_of_a_pixel_buffer", |surface_id| {
                    SurfaceHandedOutAsARawHandle::PixelBuffer(surface_id)
                }),
            ];
            for (name, surface_of) in exports {
                let exporting_client = Arc::clone(&exchange_client);
                let sent = sent.clone_ref(python);
                let export_a_raw_handle = pyo3::types::PyCFunction::new_closure(
                    python,
                    None,
                    None,
                    move |arguments, _keywords| -> PyResult<usize> {
                        let python = arguments.py();
                        let surface_id: String = arguments.get_item(0)?.extract()?;
                        super::gpu_context::export_a_raw_handle_once_ordered(
                            python,
                            Some(&exporting_client),
                            Some(surface_of(&surface_id)),
                            || sent.bind(python).len(),
                        )
                    },
                )
                .unwrap();
                globals.set_item(name, export_a_raw_handle).unwrap();
            }
        }
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        {
            // What a write of the pooled frame `surface_id` names carries
            // downstream, as `(image_layout, timeline_value)`; `None` for a
            // frame the helper knows no descriptor of.
            let describing_client = Arc::clone(&exchange_client);
            let descriptor_a_write_carries = pyo3::types::PyCFunction::new_closure(
                python,
                None,
                None,
                move |arguments, _keywords| -> PyResult<Option<(i32, u64)>> {
                    let surface_id: String = arguments.get_item(0)?.extract()?;
                    Ok(describing_client
                        .descriptor_of_the_pooled_gpu_frame_named(&surface_id)
                        .map(|descriptor| (descriptor.image_layout, descriptor.timeline_value)))
                },
            )
            .unwrap();
            globals
                .set_item("descriptor_a_write_carries", descriptor_a_write_carries)
                .unwrap();
        }
        globals
            .set_item(
                "FrameDroppedAtTheFramesInFlightBudget",
                python.get_type::<super::FrameDroppedAtTheFramesInFlightBudget>(),
            )
            .unwrap();
        let batches = (0..4)
            .map(|_| {
                Bound::new(
                    python,
                    PythonPassList::new(Some(Arc::clone(&exchange_client))),
                )
                .unwrap()
            })
            .collect::<Vec<_>>();
        for (index, batch) in batches.iter().enumerate() {
            globals.set_item(format!("batch_{index}"), batch).unwrap();
        }
        if let Err(raised) = python.run(&CString::new(source).unwrap(), Some(&globals), None) {
            raised.print(python);
            panic!("the Python under test raised: {raised}");
        }
    });
}

#[test]
fn a_batch_sends_its_draws_in_order_as_one_op() {
    run_against_a_stand_in_parent(
        r#"
with batch_0 as frame:
    draw_into(frame, first, "middle")
    draw_into(frame, second, "target")
assert [op["op"] for op in sent] == ["declare_frame_program"], sent
draws = draws_of(sent[0])
assert [draw["kernel_id"] for draw in draws] == ["kernel-first", "kernel-second"], draws
assert [color_targets_of(sent[0], draw) for draw in draws] == [["middle"], ["target"]], draws
assert surfaces_of(sent[0]) == ["source", "middle", "target"], "each surface is named once"
assert all(draw["bindings"][0]["resource"] == 0 for draw in draws), draws
"#,
    );
}

#[test]
fn a_batch_splits_its_round_trip_into_the_engines_parts_the_wire_and_its_building() {
    run_against_a_stand_in_parent(
        r#"
reply_times.update(
    parent_handled_ms=10.0,
    parent_decode_ms=1.0,
    binding_resolution_ms=2.0,
    cpu_ms_through_the_submit=3.0,
    gpu_wait_ms=3.5,
)
assert batch_0.wire_ms is None and batch_0.parent_other_ms is None and batch_0.building_ms is None
assert batch_0.sent_ns is None and batch_0.returned_ns is None
with batch_0 as frame:
    draw_into(frame, first, "target")
assert frame.parent_other_ms == 0.5, frame.parent_other_ms
round_trip_ms = frame.wire_ms + 10.0
assert 0.0 <= round_trip_ms < 1000.0, frame.wire_ms
assert 0.0 <= frame.building_ms < 1000.0, frame.building_ms
assert 0 < frame.sent_ns <= frame.returned_ns, (frame.sent_ns, frame.returned_ns)
"#,
    );
}

#[test]
fn a_lists_copies_and_fills_go_with_its_draws_in_call_order_and_a_list_of_none_sends_none() {
    run_against_a_stand_in_parent(
        r#"
with batch_0 as frame:
    frame.copy("camera-frame", "card-landing", name="cards")
    draw_into(frame, first, "nearness")
    frame.copy("nearness", "depth-out")
with batch_1 as frame:
    draw_into(frame, second, "target")
assert [op["op"] for op in sent] == ["declare_frame_program"] * 2, sent
first_list = sent[0]
assert [one_pass["kind"] for one_pass in first_list["passes"]] == ["copy", "draw", "copy"], first_list
copy_in, _, copy_out = first_list["passes"]
assert copy_in["name"] == "cards" and "name" not in copy_out, first_list
assert [surface_named(first_list, copy_in[side]) for side in ("source", "destination")] == [
    "camera-frame",
    "card-landing",
], first_list
assert [surface_named(first_list, copy_out[side]) for side in ("source", "destination")] == [
    "nearness",
    "depth-out",
], first_list
assert [one_pass["kind"] for one_pass in sent[1]["passes"]] == ["draw"], sent[1]
try:
    batch_0.copy("a", "b")
except RuntimeError:
    pass
else:
    raise AssertionError("a copy into a list that has run was taken")
"#,
    );
}

#[test]
fn a_batch_left_by_a_raise_or_with_no_draws_sends_nothing() {
    run_against_a_stand_in_parent(
        r#"
try:
    with batch_0 as frame:
        draw_into(frame, first, "target")
        raise KeyError("the frame gave up")
except KeyError:
    pass
else:
    raise AssertionError("the batch swallowed the exception that discarded it")
with batch_1:
    pass
assert sent == [], sent
"#,
    );
}

#[test]
fn a_batch_refuses_a_draw_before_it_is_entered_and_after_it_ran() {
    run_against_a_stand_in_parent(
        r#"
def refused(attempt, words):
    try:
        attempt()
    except (RuntimeError, ValueError) as refusal:
        assert words in str(refusal), refusal
    else:
        raise AssertionError(f"not refused: {words}")

refused(lambda: draw_into(batch_0, first, "target"), "never entered")

with batch_1 as frame:
    draw_into(frame, first, "middle")
refused(lambda: draw_into(batch_1, second, "target"), "already run")

assert len(sent) == 1 and [d["kernel_id"] for d in draws_of(sent[0])] == ["kernel-first"], sent
"#,
    );
}

/// Fail-without-fix: refuse a kernel's second draw and the list never holds
/// it; take one past the most and the engine refuses the list past the kernel's ring.
#[test]
fn one_kernel_drawn_again_in_a_list_is_taken_up_to_the_most_one_list_draws() {
    run_against_a_stand_in_parent(
        r#"
with batch_1 as frame:
    for target in range(16):
        draw_into(frame, first, f"target-{target}")
    draw_into(frame, second, "other")
    try:
        draw_into(frame, first, "one-too-many")
    except ValueError as refusal:
        assert "already drawn 16 times in this pass list" in str(refusal), refusal
    else:
        raise AssertionError("a seventeenth draw of one kernel was taken")

draws = draws_of(sent[0])
assert all("frame_index" not in d for d in draws), "the engine picks each draw's slot"
assert [d["kernel_id"] for d in draws] == ["kernel-first"] * 16 + ["kernel-second"]
"#,
    );
}

#[test]
fn a_batch_refuses_a_second_entry_and_a_draw_missing_a_declared_binding() {
    run_against_a_stand_in_parent(
        r#"
with batch_0 as frame:
    draw_into(frame, first, "middle")
    try:
        with batch_0:
            pass
    except RuntimeError as refusal:
        assert "already entered" in str(refusal), refusal
    else:
        raise AssertionError("a list was entered twice")
    assert sent == [], "the refused inner scope ran nothing"
    try:
        frame.draw(second, bindings={}, color_targets=["target"], extent=(64, 64), vertex_count=3)
    except ValueError as refusal:
        assert "source_image" in str(refusal), refusal
    else:
        raise AssertionError("a draw binding nothing to a declared binding was recorded")
assert len(sent) == 1 and [d["kernel_id"] for d in draws_of(sent[0])] == ["kernel-first"], sent
"#,
    );
}

#[test]
fn a_batch_takes_its_color_targets_from_an_iterator() {
    run_against_a_stand_in_parent(
        r#"
with batch_0 as frame:
    frame.draw(
        first,
        bindings={"source_image": "source"},
        color_targets=iter(["target"]),
        extent=(64, 64),
        vertex_count=3,
    )
assert color_targets_of(sent[0], draws_of(sent[0])[0]) == ["target"], sent
"#,
    );
}

#[test]
fn a_draw_sends_several_color_targets_and_keeps_the_ones_keep_names() {
    run_against_a_stand_in_parent(
        r#"
with batch_0 as frame:
    frame.draw(
        first,
        bindings={"source_image": "source"},
        color_targets=["color", "normals"],
        extent=(64, 64),
        vertex_count=3,
        depth_target="depth",
        keep=["normals", "depth"],
    )
    draw_into(frame, second, "target")
first_draw, second_draw = draws_of(sent[0])
assert color_targets_of(sent[0], first_draw) == ["color", "normals"], first_draw
assert [target["load"] for target in first_draw["color_targets"]] == ["clear", "load"], first_draw
assert first_draw["depth_target"]["load"] == "load", first_draw
assert surface_named(sent[0], first_draw["depth_target"]["resource"]) == "depth", first_draw
assert [target["load"] for target in second_draw["color_targets"]] == ["clear"], second_draw
assert "depth_target" not in second_draw, second_draw

try:
    first.draw(
        bindings={"source_image": "source"},
        color_targets=["color"],
        extent=(64, 64),
        vertex_count=3,
        keep=["elsewhere"],
    )
except ValueError as refusal:
    assert 'keep names "elsewhere"' in str(refusal), refusal
else:
    raise AssertionError("a draw kept a surface it does not render into")
try:
    first.draw(
        bindings={"source_image": "source"},
        color_targets=["color"],
        extent=(64, 64),
        vertex_count=3,
        keep="color",
    )
except TypeError as refusal:
    assert "keep is a list of targets" in str(refusal), refusal
else:
    raise AssertionError("a bare surface id was read as a list of characters")
assert len(sent) == 1, sent
"#,
    );
}

#[test]
fn a_draw_into_chosen_levels_sends_one_level_per_color_target() {
    run_against_a_stand_in_parent(
        r#"
with batch_0 as frame:
    frame.draw(
        first,
        bindings={"source_image": "source"},
        color_targets=["color", "normals"],
        extent=(8, 8),
        vertex_count=3,
        color_target_mip_levels=[3, 0],
    )
    draw_into(frame, second, "target")
first_draw, second_draw = draws_of(sent[0])
assert [target["mip_level"] for target in first_draw["color_targets"]] == [3, 0], first_draw
assert [target["mip_level"] for target in second_draw["color_targets"]] == [0], second_draw

try:
    first.draw(
        bindings={"source_image": "source"},
        color_targets=["color", "normals"],
        extent=(8, 8),
        vertex_count=3,
        color_target_mip_levels=[3],
    )
except ValueError as refusal:
    assert "names 1 levels for 2 color targets" in str(refusal), refusal
else:
    raise AssertionError("a draw sent fewer levels than color targets")
"#,
    );
}

#[test]
fn a_draw_into_chosen_faces_sends_one_face_per_color_target() {
    run_against_a_stand_in_parent(
        r#"
with batch_0 as frame:
    frame.draw(
        first,
        bindings={"source_image": "source"},
        color_targets=["color", "normals"],
        extent=(8, 8),
        vertex_count=3,
        color_target_array_layers=[4, 0],
    )
    draw_into(frame, second, "target")
first_draw, second_draw = draws_of(sent[0])
assert [target["array_layer"] for target in first_draw["color_targets"]] == [4, 0], first_draw
assert [target["array_layer"] for target in second_draw["color_targets"]] == [0], second_draw

try:
    first.draw(
        bindings={"source_image": "source"},
        color_targets=["color", "normals"],
        extent=(8, 8),
        vertex_count=3,
        color_target_array_layers=[4],
    )
except ValueError as refusal:
    assert "names 1 faces for 2 color targets" in str(refusal), refusal
else:
    raise AssertionError("a draw sent fewer faces than color targets")
"#,
    );
}

#[test]
fn a_draw_sends_each_uniform_buffers_bytes_by_name_and_refuses_anything_but_bytes_for_one() {
    run_against_a_stand_in_parent(
        r#"
with batch_0 as frame:
    frame.draw(lit, bindings={"source_image": "source", "values": b"\x01\x02\xff"},
               color_targets=["target"], extent=(64, 64), vertex_count=3)
(draw,) = draws_of(sent[0])
assert draw["uniform_buffers"] == [{"name": "values", "bytes_hex": "0102ff"}], draw
assert [binding["name"] for binding in draw["bindings"]] == ["source_image"], draw
with batch_1 as frame:
    draw_into(frame, first, "target")
assert "uniform_buffers" not in draws_of(sent[1])[0], "a kernel with no uniform buffer sends none"
try:
    with batch_2 as frame:
        frame.draw(lit, bindings={"source_image": "source", "values": "a-surface"},
                   color_targets=["target"], extent=(64, 64), vertex_count=3)
except TypeError as refusal:
    assert "is a uniform buffer; pass the bytes it holds" in str(refusal), refusal
else:
    raise AssertionError("a uniform buffer bound to a surface was taken")
assert len(sent) == 2, sent
"#,
    );
}

#[test]
fn a_batch_the_engine_dropped_raises_the_drop_naming_it_past_an_except_exception() {
    run_against_a_stand_in_parent(
        r#"
reply_times.update(batch_number=7, dropped_at_the_frames_in_flight_budget=True)
ran_past_the_drop = False
try:
    try:
        with batch_0 as frame:
            draw_into(frame, first, "target")
        ran_past_the_drop = True
    except Exception:
        raise AssertionError("an `except Exception` caught the drop")
except FrameDroppedAtTheFramesInFlightBudget as dropped:
    assert "pass list 7" in str(dropped), dropped
else:
    raise AssertionError("a batch the engine dropped did not raise")
assert not ran_past_the_drop
assert issubclass(FrameDroppedAtTheFramesInFlightBudget, BaseException)
assert not issubclass(FrameDroppedAtTheFramesInFlightBudget, Exception)
"#,
    );
}

#[test]
fn a_batch_names_its_frame_only_while_a_call_of_the_per_frame_function_runs() {
    run_against_a_stand_in_parent(
        r#"
with batch_0 as frame:
    draw_into(frame, first, "target")
assert "frame_number" not in sent[0], sent[0]
"#,
    );
    crate::python_helper_scheduling_loop::run_as_the_next_call_of_the_per_frame_function(|| {
        assert!(crate::python_helper_scheduling_loop::the_frame_this_helper_runs().is_some());
        assert!(
            std::thread::spawn(crate::python_helper_scheduling_loop::the_frame_this_helper_runs)
                .join()
                .unwrap()
                .is_none(),
            "a thread other than the one running the call draws in no frame"
        );
        run_against_a_stand_in_parent(
            r#"
with batch_0 as frame:
    draw_into(frame, first, "target")
assert sent[0]["frame_number"] >= 1, sent[0]
"#,
        );
    });
    assert!(crate::python_helper_scheduling_loop::the_frame_this_helper_runs().is_none());
}

#[test]
fn the_gpu_times_a_lone_draws_reply_carries_are_handed_on_by_the_next_batch() {
    run_against_a_stand_in_parent(
        r#"
reply_times.update(
    batch_number=4,
    gpu_times_of_completed_batches=[
        {"batch_number": 3, "gpu_time_of_each_pass": [{"name": "drawn", "ms": 0.5}], "gpu_execution_ms": 0.75}
    ],
)
first.draw(bindings={"source_image": "source"}, color_targets=["target"], extent=(64, 64), vertex_count=3)
reply_times.update(batch_number=5, gpu_times_of_completed_batches=[])
with batch_0 as frame:
    draw_into(frame, second, "target")
assert frame.batch_number == 5, frame.batch_number
handed_on = [(times.batch_number, times.gpu_time_of_each_pass, times.gpu_execution_ms)
             for times in frame.gpu_times_of_completed_batches]
assert handed_on == [(3, [("drawn", 0.5)], 0.75)], handed_on
"#,
    );
}

#[test]
fn a_node_drawing_alone_frame_after_frame_keeps_only_the_newest_gpu_times_for_a_later_batch() {
    run_against_a_stand_in_parent(
        r#"
for lone_draw in range(20):
    reply_times.update(
        batch_number=lone_draw,
        gpu_times_of_completed_batches=[
            {"batch_number": lone_draw - 1, "gpu_time_of_each_pass": [{"name": "drawn", "ms": 0.5}], "gpu_execution_ms": 0.5}
        ],
    )
    first.draw(bindings={"source_image": "source"}, color_targets=["target"], extent=(64, 64), vertex_count=3)
reply_times.update(batch_number=20, gpu_times_of_completed_batches=[])
with batch_0 as frame:
    draw_into(frame, second, "target")
handed_on = [times.batch_number for times in frame.gpu_times_of_completed_batches]
assert handed_on == list(range(11, 19)), handed_on
"#,
    );
}

#[test]
fn a_list_of_copies_alone_sends_them_in_call_order_each_surface_named_once() {
    run_against_a_stand_in_parent(
        r#"
with batch_0 as frame:
    frame.copy("a", "b", name="first copy")
    frame.copy("b", "c", name="second copy")
(op,) = sent
assert op["op"] == "declare_frame_program", op
assert surfaces_of(op) == ["a", "b", "c"], op
assert [(one_pass["kind"], one_pass["name"], one_pass["source"], one_pass["destination"])
        for one_pass in op["passes"]] == [
    ("copy", "first copy", 0, 1),
    ("copy", "second copy", 1, 2),
], op
"#,
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_textures_raw_handle_goes_out_only_once_the_engine_ordered_its_export() {
    run_against_a_stand_in_parent(
        r#"
sent_as_it_went_out = export_a_raw_handle_of_a_texture("texture-7")
assert [op["op"] for op in sent] == ["order_a_raw_handle_export"], sent
assert sent[0]["surface_id"] == "texture-7", sent[0]
assert sent_as_it_went_out == 1, "the handle went out before the engine was asked to order it"

refusals.append("the texture's writes did not complete")
try:
    export_a_raw_handle_of_a_texture("texture-8")
except Exception as refused:
    assert "did not complete" in str(refused), refused
else:
    raise AssertionError("a refused ordering handed the raw handle out")
assert [op["surface_id"] for op in sent] == ["texture-7", "texture-8"], sent
"#,
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_pixel_buffers_raw_handle_goes_out_only_once_the_engine_ordered_its_export() {
    run_against_a_stand_in_parent(
        r#"
sent_as_it_went_out = export_a_raw_handle_of_a_pixel_buffer("pixel-buffer-3")
assert [op["op"] for op in sent] == ["order_a_raw_handle_export"], sent
assert sent[0]["surface_id"] == "pixel-buffer-3", sent[0]
assert sent[0]["of_a_pixel_buffer"] is True, sent[0]
assert sent_as_it_went_out == 1, "the handle went out before the engine was asked to order it"

export_a_raw_handle_of_a_texture("texture-4")
assert "of_a_pixel_buffer" not in sent[1], sent[1]
"#,
    );
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
#[test]
fn a_list_names_what_the_engine_holds_for_it_by_what_it_is_and_answers_the_frame_it_exported() {
    run_against_a_stand_in_parent(
        r#"
class Ring:
    output_pool_key = "pool-of-the-ring"
    depth = 3
    texture_format = "rgba8_unorm"
    texture_usage = ["render_attachment", "texture_binding"]

ring = Ring()
reply_times["exported_frames"] = [{"resource": 1, "handle_id": "slot-of-the-ring#4"}]
with batch_0 as frame:
    exported = frame.export(ring, 64, 32)
    assert frame.export(ring, 64, 32).width == 64, "an export named again is the one already held"
    between = frame.transient("between", 64, 32, "rgba16_float", ["render_attachment", "texture_binding"])
    previous, current = frame.temporal_history("trail", 64, 32, "rgba16_float", ["texture_binding"])
    draw_into(frame, first, exported)
    draw_into(frame, second, between)
    frame.copy(previous, current)
    try:
        frame.exported(ring)
        raise AssertionError("a frame is exported only once the list has run")
    except RuntimeError as refused:
        assert "has not run yet" in str(refused), refused
    try:
        frame.export(ring, 128, 32)
        raise AssertionError("an export of another extent in one list is refused")
    except ValueError as refused:
        assert "another extent" in str(refused), refused
(op,) = sent
fixed_64_by_32 = {"fixed": {"width": 64, "height": 32}}
trail_shape = {"extent_rule": fixed_64_by_32, "format": "rgba16_float", "usage": ["texture_binding"]}
assert op["resources"] == [
    {"surface_id": "source"},
    {"export": {"output_pool_key": "pool-of-the-ring", "rotation_depth": 3,
                "shape": {"extent_rule": fixed_64_by_32, "format": "rgba8_unorm",
                          "usage": ["render_attachment", "texture_binding"]}}},
    {"transient": {"name": "between",
                   "shape": {"extent_rule": fixed_64_by_32, "format": "rgba16_float",
                             "usage": ["render_attachment", "texture_binding"]}}},
    {"history": {"name": "trail", "shape": trail_shape, "view": {"previous": {}}}},
    {"history": {"name": "trail", "shape": trail_shape, "view": "current"}},
], op["resources"]
assert [draw["render_area"] for draw in draws_of(op)] == [{"fixed": {"width": 64, "height": 64}}] * 2, op
assert [[target["resource"] for target in draw["color_targets"]] for draw in draws_of(op)] == [[1], [2]], op
(copied,) = [one_pass for one_pass in op["passes"] if one_pass["kind"] == "copy"]
assert (copied["source"], copied["destination"]) == (3, 4), copied
assert frame.exported(ring).surface_id == "slot-of-the-ring#4"
try:
    frame.exported(type("Other", (), {"output_pool_key": "another pool"})())
    raise AssertionError("a ring the list exported nothing through is refused")
except RuntimeError as refused:
    assert "exported nothing through" in str(refused), refused
"#,
    );
}

/// The frame a list exported carries downstream the layout its run left it in
/// and the value its submission signals on the frame's `produce_done`
/// timeline, so a reader on another device waits for the list's writes.
///
/// Mental-revert: noting the exported frame only once its handle is built,
/// after the run's layouts were applied, leaves its descriptor at layout 0
/// and value 0, and a reader waits on nothing.
#[cfg(any(target_os = "linux", target_os = "windows"))]
#[test]
fn a_frame_a_list_exported_carries_the_layout_and_completion_value_its_run_left() {
    run_against_a_stand_in_parent(
        r#"
class Ring:
    output_pool_key = "pool-of-the-ring"
    depth = 3
    texture_format = "rgba8_unorm"
    texture_usage = ["render_attachment", "texture_binding"]

ring = Ring()
reply_times["exported_frames"] = [{
    "resource": 1,
    "handle_id": "slot-of-the-ring#4",
    "gpu_pool_slot_frame": {"pool": "0f" * 16, "slot": 2, "generation": "4"},
    "timeline_value": "17",
}]
reply_times["texture_layouts_after_the_run"] = [
    {"surface_id": "slot-of-the-ring#4", "image_layout": 5, "timeline_value": "17"},
]
with batch_0 as frame:
    draw_into(frame, first, frame.export(ring, 64, 32))
assert frame.exported(ring).surface_id == "slot-of-the-ring#4"
assert descriptor_a_write_carries("slot-of-the-ring#4") == (5, 17), \
    descriptor_a_write_carries("slot-of-the-ring#4")
"#,
    );
}

/// A texture one list declared names nothing in another list, even one that
/// declares a texture of the same name: binding it there is refused before
/// anything is sent, and each list's own declaration names its own texture.
///
/// Mental-revert: naming a list's textures by their names alone has the
/// second list bind its own `between`, of another extent, where the first
/// list's was passed.
#[cfg(any(target_os = "linux", target_os = "windows"))]
#[test]
fn a_texture_one_list_declared_is_refused_in_another_list() {
    run_against_a_stand_in_parent(
        r#"
usage = ["render_attachment", "texture_binding"]
with batch_0 as frame:
    between_of_the_first_list = frame.transient("between", 64, 32, "rgba16_float", usage)
    previous_of_the_first_list, _ = frame.temporal_history("trail", 64, 32, "rgba16_float", usage)
    draw_into(frame, first, between_of_the_first_list)
(first_op,) = sent
assert first_op["resources"][1] == {"transient": {"name": "between", "shape": {
    "extent_rule": {"fixed": {"width": 64, "height": 32}}, "format": "rgba16_float", "usage": usage}}}, \
    "the engine names the transient by its name alone"

for later_batch, passed_from_the_first_list in [
    (batch_1, between_of_the_first_list),
    (batch_2, previous_of_the_first_list),
]:
    try:
        with later_batch as frame:
            frame.transient("between", 128, 64, "rgba16_float", usage)
            frame.temporal_history("trail", 128, 64, "rgba16_float", usage)
            draw_into(frame, first, passed_from_the_first_list)
    except RuntimeError as refused:
        assert "another pass list" in str(refused), refused
    else:
        raise AssertionError("a texture another list declared was bound in this one")
    assert len(sent) == 1, "a list binding another list's texture sends nothing"

with batch_3 as frame:
    between_of_the_third_list = frame.transient("between", 128, 64, "rgba16_float", usage)
    draw_into(frame, first, between_of_the_third_list)
third_op = sent[-1]
assert third_op["resources"][1]["transient"]["name"] == "between", third_op["resources"]
assert third_op["resources"][1]["transient"]["shape"]["extent_rule"]["fixed"]["width"] == 128, \
    third_op["resources"]
"#,
    );
}
