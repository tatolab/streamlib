// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A frame program against a stand-in parent that records each declaration
//! it is sent and answers it with the layout a test names, and a stand-in
//! engine answering each delta over a real shared-memory channel: the
//! declaration each builder sends, the delta each frame writes at the
//! reply's places, and each answer read back.

use std::ffi::CString;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pyo3::exceptions::{PyKeyboardInterrupt, PyRuntimeError};
use pyo3::prelude::*;
use pyo3::types::{PyCFunction, PyDict};
use streamlib::sdk::iceoryx2::{
    FrameProgramChannelServiceNames, FrameProgramDelta, FrameProgramDeltaImportedSlot,
    FrameProgramTickAnswered, FrameProgramTickOutcome, FrameProgramTickRefusal, Iceoryx2Node,
};

use super::super::PythonGpuContextLimitedAccess;
use super::super::kernels::{PythonComputeKernel, PythonGraphicsKernel, ReflectedKernelBinding};
use super::super::pass_list_gpu_times::FrameDroppedAtTheFramesInFlightBudget;
use super::{PythonFrameProgram, a_refusal_raised_as, frame_program_refused_class};
use crate::python_helper_process_pixel_exchange::HelperProcessGpuExchangeClient;
use crate::python_node_link_data_access::tests::put_the_project_distribution_source_on_sys_path;

/// Longest the test waits on the stand-in engine.
const LONGEST_A_TEST_WAITS: Duration = Duration::from_secs(5);

/// The published id of the pooled frame the stand-in helper read, which an
/// imported slot names.
pub(super) const A_FRAME_THIS_HELPER_READ: &str = "camera-slot-3#7";

/// The imported slot of a delta naming [`A_FRAME_THIS_HELPER_READ`]: the
/// pool, slot and generation its read carried.
pub(super) const THE_SLOT_OF_A_FRAME_THIS_HELPER_READ: FrameProgramDeltaImportedSlot =
    FrameProgramDeltaImportedSlot {
        pool: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16],
        slot: 3,
        ready_or_previous: 0,
        generation: 7,
    };

/// The parent as the helper's exchange client reaches it: each op recorded,
/// and answered with the next of `replies`, or refused with the next of
/// `refusals`.
const STAND_IN_PARENT: &str = r#"
import types

sent = []
replies = []
refusals = []

def escalate_request_to_parent(op, timeout_seconds=None):
    sent.append(op)
    if refusals:
        raise RuntimeError(refusals.pop(0))
    return replies.pop(0)

def release_to_parent_without_waiting(release_op):
    pass

def retained(epoch, arena_bytes, slots, selectors=(), histories=(), imports=(), program_id=41):
    return {
        "result": "ok",
        "request_id": "",
        "handle_id": "",
        "frame_program": {
            "program_id": program_id,
            "epoch": epoch,
            "layout_version": 1,
            "arena_bytes": arena_bytes,
            "slots": list(slots),
            "selectors": list(selectors),
            "histories": list(histories),
            "imports": list(imports),
            "delta_service_name": channel[0],
            "answer_service_name": channel[1],
        },
    }

def slot(pass_place, kind, offset, size, uniform_buffer=None):
    entry = {"pass": pass_place, "kind": kind, "offset": offset, "size": size}
    if uniform_buffer is not None:
        entry["uniform_buffer"] = uniform_buffer
    return entry

def raised(call):
    try:
        call()
    except BaseException as raised:
        return raised
    raise AssertionError("the call did not raise")

ring = types.SimpleNamespace(
    output_pool_key="node-output-texture-ring-of-a-test",
    depth=3,
    texture_format="rgba8_unorm",
    texture_usage=["render_attachment", "texture_binding"],
)
"#;

/// A stand-in engine's side of a new channel, answering each delta it is
/// handed with what `answer` makes of it, and handing the test each delta.
pub(super) struct StandInEngine {
    service_names: FrameProgramChannelServiceNames,
    deltas: mpsc::Receiver<FrameProgramDelta>,
}

impl StandInEngine {
    pub(super) fn answering(
        answer: impl Fn(&FrameProgramDelta) -> FrameProgramTickAnswered + Send + 'static,
    ) -> Self {
        Self::answering_some(move |delta| Some(answer(delta)))
    }

    /// [`Self::answering`], a delta `answer` makes nothing of left unanswered.
    pub(super) fn answering_some(
        answer: impl Fn(&FrameProgramDelta) -> Option<FrameProgramTickAnswered> + Send + 'static,
    ) -> Self {
        let service_names =
            FrameProgramChannelServiceNames::of_a_new_channel_of("wheel-frame-program-scope-test");
        let engine = Iceoryx2Node::for_this_test_process()
            .create_frame_program_channel_of_the_engine(service_names.clone())
            .expect("the stand-in engine creates the channel");
        let (deltas_tx, deltas) = mpsc::channel();
        std::thread::spawn(move || {
            loop {
                if engine.wait_for_a_delta().is_err() {
                    return;
                }
                let answered = engine.answer_each_delta_received(|delta, _| {
                    let _ = deltas_tx.send(*delta);
                    answer(delta)
                });
                if answered.is_err() {
                    return;
                }
            }
        });
        Self {
            service_names,
            deltas,
        }
    }

    /// A stand-in engine answering each delta it is handed `outcome`.
    pub(super) fn answering_each(outcome: FrameProgramTickOutcome) -> Self {
        Self::answering(move |delta| answered(delta, outcome))
    }

    pub(super) fn next_delta(&self) -> FrameProgramDelta {
        self.deltas
            .recv_timeout(LONGEST_A_TEST_WAITS)
            .expect("the stand-in engine was handed a delta")
    }
}

/// An answer to `delta` with `outcome`, the engine's socket count `1234`.
pub(super) fn answered(
    delta: &FrameProgramDelta,
    outcome: FrameProgramTickOutcome,
) -> FrameProgramTickAnswered {
    let mut answered =
        FrameProgramTickAnswered::of(delta.program_id, delta.epoch, delta.tick, outcome);
    answered.batch_number = 7;
    answered.bytes_read_from_the_helpers_sockets = 1234;
    answered
}

/// Run `source` with the stand-in parent's names, `channel` naming
/// `engine`'s services, and in its globals: `program`, a frame program
/// `"blur"`; `gpu`, the node's limited GPU capability; `lit`, a graphics
/// kernel sampling `source_image` and filling the uniform buffer `values`,
/// with 16 bytes of push constants; `paint`, one with 16 bytes of push
/// constants and no binding; `compute`, a compute kernel writing
/// `destination`; and `ring`, a node output ring. The pooled frame
/// [`A_FRAME_THIS_HELPER_READ`] is one this helper read.
pub(super) fn run_against_a_stand_in_parent(engine: &StandInEngine, source: &str) {
    run_against_a_stand_in_parent_preparing(engine, source, |_, _| {});
}

/// Set `the_next_tick_waits_a_moment(program)` in `globals`: the program's
/// next tick is taken for unanswered after a moment.
pub(super) fn let_the_next_tick_wait_a_moment(globals: &Bound<'_, PyDict>) {
    let the_next_tick_waits_a_moment = PyCFunction::new_closure(
        globals.py(),
        None,
        None,
        |arguments, _keywords| -> PyResult<()> {
            let program: Py<PythonFrameProgram> = arguments.get_item(0)?.extract()?;
            let state = program.get().state.lock();
            let declared = state.declared.as_ref().expect("the program is declared");
            declared
                .channel
                .wait_on_the_next_tick_at_most(Duration::from_millis(100));
            Ok(())
        },
    )
    .unwrap();
    globals
        .set_item("the_next_tick_waits_a_moment", the_next_tick_waits_a_moment)
        .unwrap();
}

/// [`run_against_a_stand_in_parent`], `prepare` first handed the helper's
/// exchange client and the globals the source runs in.
pub(super) fn run_against_a_stand_in_parent_preparing(
    engine: &StandInEngine,
    source: &str,
    prepare: impl FnOnce(&Arc<HelperProcessGpuExchangeClient>, &Bound<'_, PyDict>),
) {
    Python::initialize();
    Python::attach(|python| {
        let globals = PyDict::new(python);
        globals
            .set_item(
                "channel",
                (
                    engine.service_names.delta.clone(),
                    engine.service_names.answer.clone(),
                ),
            )
            .unwrap();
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
            "helper:frame-program-test".to_string(),
        ));
        exchange_client
            .note_the_iceoryx2_node_of_this_helper(Iceoryx2Node::for_this_test_process());
        let read = PyDict::new(python);
        read.set_item("pool", "0102030405060708090a0b0c0d0e0f10")
            .unwrap();
        read.set_item("slot", 3).unwrap();
        read.set_item("generation", "7").unwrap();
        exchange_client
            .note_the_pooled_frame_an_acquire_answered(
                A_FRAME_THIS_HELPER_READ,
                Some(read.as_any()),
            )
            .unwrap();
        let graphics_kernel = |kernel_id: &str, bindings: &[(&str, &str)]| {
            Bound::new(
                python,
                PythonGraphicsKernel {
                    kernel_id: kernel_id.to_string(),
                    push_constant_size: 16,
                    reflected_binding_kinds: bindings
                        .iter()
                        .map(|(name, kind)| ReflectedKernelBinding {
                            name: (*name).to_string(),
                            kind: (*kind).to_string(),
                        })
                        .collect(),
                    helper_process_exchange_client: Arc::clone(&exchange_client),
                },
            )
            .unwrap()
        };
        globals
            .set_item(
                "lit",
                graphics_kernel(
                    "kernel-lit",
                    &[
                        ("source_image", "sampled_texture"),
                        ("values", "uniform_buffer"),
                    ],
                ),
            )
            .unwrap();
        globals
            .set_item("paint", graphics_kernel("kernel-paint", &[]))
            .unwrap();
        globals
            .set_item(
                "compute",
                Bound::new(
                    python,
                    PythonComputeKernel::registered(
                        "kernel-compute".to_string(),
                        0,
                        vec![ReflectedKernelBinding {
                            name: "destination".to_string(),
                            kind: "storage_image".to_string(),
                        }],
                        Arc::clone(&exchange_client),
                    ),
                )
                .unwrap(),
            )
            .unwrap();
        globals
            .set_item(
                "gpu",
                Bound::new(
                    python,
                    PythonGpuContextLimitedAccess::new_for_helper_process(Some(Arc::clone(
                        &exchange_client,
                    ))),
                )
                .unwrap(),
            )
            .unwrap();
        globals
            .set_item(
                "program",
                PythonFrameProgram::of_this_node(
                    python,
                    "blur",
                    Some(Arc::clone(&exchange_client)),
                )
                .unwrap(),
            )
            .unwrap();
        put_the_project_distribution_source_on_sys_path(python);
        globals
            .set_item(
                "FrameProgramRefused",
                frame_program_refused_class(python).unwrap(),
            )
            .unwrap();
        globals
            .set_item(
                "FrameDroppedAtTheFramesInFlightBudget",
                python.get_type::<FrameDroppedAtTheFramesInFlightBudget>(),
            )
            .unwrap();
        globals
            .set_item(
                "ComputeKernelReleased",
                python.get_type::<super::super::ComputeKernelReleased>(),
            )
            .unwrap();
        prepare(&exchange_client, &globals);
        if let Err(raised) = python.run(&CString::new(source).unwrap(), Some(&globals), None) {
            raised.print(python);
            panic!("the Python under test raised: {raised}");
        }
    });
}

/// The arena words at `offset`, `count` of them, as four-byte little-endian
/// integers.
pub(super) fn words_at(delta: &FrameProgramDelta, offset: usize, count: usize) -> Vec<u32> {
    delta.arena[offset..offset + 4 * count]
        .chunks(4)
        .map(|word| u32::from_le_bytes(word.try_into().unwrap()))
        .collect()
}

/// The declaration of a draw of `lit` whose push constants and uniform
/// buffer are per-frame values, whose draw counts are, enabled by `"lit"`,
/// sampling through a selector between two surfaces: the Python that
/// declares it, and the reply laying its arena out.
pub(super) const DECLARE_A_DRAW_OF_LIT: &str = r#"
replies.append(retained(
    epoch=3,
    arena_bytes=61,
    slots=[
        slot(0, "push_constants", 0, 16),
        slot(0, "uniform_buffer", 16, 16, uniform_buffer="values"),
        slot(0, "draw_counts", 32, 28),
    ],
    selectors=[{"name": "source", "offset": 60, "candidates": 2}],
))
with program.declare() as declaration:
    tint = declaration.per_frame_bytes("tint", bytes(range(16)))
    values = declaration.per_frame_bytes("values", bytes([9] * 16))
    counts = declaration.per_frame_draw_counts("counts")
    source = declaration.selector("source", ["surface-a", "surface-b"])
    declaration.draw(
        lit,
        bindings={"source_image": source, "values": values},
        color_targets=["target"],
        extent=(64, 32),
        vertex_count=3,
        push_constants=tint,
        name="lit",
        enabled_by="lit",
        draw_counts=counts,
    )
"#;

/// The declaration names the program, and each pass its enable bit, the
/// values it takes per frame and its selector, every resource numbered
/// once; a frame then writes the values it sets at the reply's places,
/// holds every other at its declared bytes, clears the enable bit it turns
/// off, and reads the engine's answer back.
#[test]
fn a_declared_draw_runs_each_frame_from_a_delta_at_the_replys_places() {
    let engine = StandInEngine::answering_each(FrameProgramTickOutcome::Submitted);
    run_against_a_stand_in_parent(
        &engine,
        &format!(
            r#"{DECLARE_A_DRAW_OF_LIT}
op = sent[-1]
assert op["op"] == "declare_frame_program" and op["program"] == "blur", op
assert [resource["surface_id"] for resource in op["resources"]] == ["surface-a", "target", "surface-b"], op["resources"]
draw = op["passes"][0]
assert draw["enable_bit"] == 0, draw
assert draw["slots"] == {{
    "push_constants": 0,
    "uniform_buffers": [{{"name": "values", "per_frame_value_number": 1}}],
    "draw_counts": 2,
}}, draw["slots"]
assert draw["push_constants_hex"] == bytes(range(16)).hex(), draw
assert op["selectors"] == [{{
    "name": "source",
    "pass": 0,
    "chooses": {{"binding": {{"name": "source_image", "element": 0}}}},
    "candidates": [0, 2],
}}], op["selectors"]
assert program.epoch == 3

with program.frame() as frame:
    frame.set(tint, bytes([7] * 16))
    frame.set_draw_counts(counts, instance_count=5)
    frame.choose(source, "surface-b")
    frame.enable("lit", False)
assert frame.tick == 1 and frame.batch_number == 7, (frame.tick, frame.batch_number)
assert frame.bytes_the_engine_read_from_this_helper == 1234
with program.frame() as next_frame:
    pass
"#
        ),
    );

    let first = engine.next_delta();
    assert_eq!(
        (
            first.program_id,
            first.epoch,
            first.layout_version,
            first.tick
        ),
        (41, 3, 1, 1)
    );
    assert_eq!(first.arena_bytes_used, 61);
    assert_eq!(&first.arena[0..16], &[7u8; 16], "the push constants it set");
    assert_eq!(
        &first.arena[16..32],
        &[9u8; 16],
        "the uniform buffer it declared"
    );
    assert_eq!(
        words_at(&first, 32, 7),
        vec![3, 0, 0, 0, 0, 5, 0],
        "the counts it set over the declared ones"
    );
    assert_eq!(first.arena[60], 1, "the candidate it chose");
    assert!(!first.pass_enabled.enables(0), "the pass it turned off");
    assert!(first.pass_enabled.enables(1), "every other bit stays set");
    assert_eq!(first.extent, [0, 0], "nothing follows an extent");

    let second = engine.next_delta();
    assert_eq!(second.tick, 2);
    assert_eq!(
        second.arena[..61],
        first.arena[..61],
        "a frame setting nothing holds what the frame before left"
    );
    assert_eq!(second.pass_enabled, first.pass_enabled);
}

/// A declaration the engine refuses raises `FrameProgramRefused` as its
/// scope is left, naming the program and the engine's refusal, and the
/// program stays undeclared, so its first frame is refused too.
#[test]
fn a_refused_declaration_raises_in_the_node_naming_the_refusal() {
    let engine = StandInEngine::answering_each(FrameProgramTickOutcome::Submitted);
    run_against_a_stand_in_parent(
        &engine,
        r#"
refusals.append("the per-frame uniform buffer `values` of pass `lit` (pass 0), 20480 bytes at byte 0, ends at byte 20480, past the 16384 bytes of a delta's arena")
def declare():
    with program.declare() as declaration:
        values = declaration.per_frame_bytes("values", bytes(16))
        declaration.draw(lit, bindings={"source_image": "surface-a", "values": values}, color_targets=["target"], extent=(8, 8), vertex_count=3, push_constants=bytes(16))
refusal = raised(declare)
assert isinstance(refusal, FrameProgramRefused), repr(refusal)
assert "frame program \"blur\"" in str(refusal), str(refusal)
assert "past the 16384 bytes of a delta's arena" in str(refusal), str(refusal)
assert program.epoch is None
assert "not declared" in str(raised(lambda: program.frame()))
"#,
    );
}

/// Each answer is read back as the declaration names it: a dropped frame
/// raises as a pass list's does, a refused one names its selector or pass,
/// and a stale one names both declarations.
#[test]
fn a_dropped_refused_or_stale_frame_raises_naming_it() {
    let next_answers = Arc::new(Mutex::new(vec![
        FrameProgramTickOutcome::DroppedAtTheFramesInFlightBudget,
        FrameProgramTickOutcome::EveryOutputSlotHeld,
        FrameProgramTickOutcome::Refused,
        FrameProgramTickOutcome::Refused,
        FrameProgramTickOutcome::StaleEpoch,
    ]));
    let engine = StandInEngine::answering(move |delta| {
        let outcome = next_answers.lock().unwrap().remove(0);
        let mut answer = answered(delta, outcome);
        match delta.tick {
            3 => {
                answer = answer.refusing(
                    FrameProgramTickRefusal::SelectorChoicePastItsCandidates,
                    None,
                    Some(0),
                );
            }
            4 => {
                answer = answer.refusing(FrameProgramTickRefusal::RunRefused, Some(0), None);
            }
            5 => answer.current_epoch = 4,
            _ => {}
        }
        answer
    });
    run_against_a_stand_in_parent(
        &engine,
        &format!(
            r#"{DECLARE_A_DRAW_OF_LIT}
def run_a_frame():
    with program.frame():
        pass
dropped = raised(run_a_frame)
assert isinstance(dropped, FrameDroppedAtTheFramesInFlightBudget), repr(dropped)
assert "budget of frames" in str(dropped), str(dropped)
held = raised(run_a_frame)
assert isinstance(held, FrameDroppedAtTheFramesInFlightBudget), repr(held)
assert "held by a consumer" in str(held), str(held)
past = raised(run_a_frame)
assert isinstance(past, FrameProgramRefused) and 'selector "source"' in str(past), str(past)
run_refused = raised(run_a_frame)
assert 'pass "lit"' in str(run_refused), str(run_refused)
stale = raised(run_a_frame)
assert "declaration 3" in str(stale) and "latest is 4" in str(stale), str(stale)
"#
        ),
    );
}

/// A frame refused because a pass it runs reads an import the frame names
/// no frame for raises naming the pass and the import by their declared
/// names.
///
/// Red with the refusal read as any refused run: the message names the pass
/// and leaves the engine's log to name the import.
#[test]
fn a_frame_refused_for_an_import_it_names_no_frame_for_names_the_pass_and_the_import() {
    let engine = StandInEngine::answering(|delta| {
        answered(delta, FrameProgramTickOutcome::Refused).refusing(
            FrameProgramTickRefusal::ImportedSlotNamesNoFrame,
            Some(0),
            Some(0),
        )
    });
    run_against_a_stand_in_parent(
        &engine,
        r#"
replies.append(retained(epoch=1, arena_bytes=0, slots=[], imports=[0]))
with program.declare() as declaration:
    camera = declaration.imported("camera", "texture", "rgba8_unorm", ["texture_binding"])
    declaration.draw(lit, bindings={"source_image": camera, "values": bytes(16)}, color_targets=["target"], extent=(64, 32), vertex_count=3, push_constants=bytes(16), name="show the camera")
def run_a_frame():
    with program.frame():
        pass
refused = raised(run_a_frame)
assert isinstance(refused, FrameProgramRefused), repr(refused)
assert (
    'pass "show the camera" reads imported:camera, and this frame names no frame for it; '
    "a frame imports one with `import_frame`"
) in str(refused), str(refused)
"#,
    );
}

/// Declaring the program again sends a new declaration, whose epoch the
/// next frame names, and a value of the earlier declaration is refused in
/// it.
#[test]
fn a_program_declared_again_runs_the_new_epoch_from_its_next_frame() {
    let engine = StandInEngine::answering_each(FrameProgramTickOutcome::Completed);
    run_against_a_stand_in_parent(
        &engine,
        &format!(
            r#"{DECLARE_A_DRAW_OF_LIT}
with program.frame():
    pass
replies.append(retained(epoch=4, arena_bytes=16, slots=[slot(0, "push_constants", 0, 16)]))
with program.declare() as declaration_again:
    tint_again = declaration_again.per_frame_bytes("tint", bytes(16))
    declaration_again.draw(lit, bindings={{"source_image": "surface-a", "values": bytes(16)}}, color_targets=["target"], extent=(64, 32), vertex_count=3, push_constants=tint_again)
assert program.epoch == 4
def set_an_earlier_value():
    with program.frame() as frame:
        frame.set(tint, bytes(16))
assert "another declaration" in str(raised(set_an_earlier_value))
with program.frame() as frame:
    frame.set(tint_again, bytes([1] * 16))
"#
        ),
    );

    assert_eq!(engine.next_delta().epoch, 3);
    let after = engine.next_delta();
    assert_eq!(
        (after.epoch, after.tick, after.arena_bytes_used),
        (4, 2, 16)
    );
    assert_eq!(&after.arena[..16], &[1u8; 16]);
}

/// A project may hold an SDK older than `FrameProgramRefused`: a package of it
/// still catches the refusal as the `RuntimeError` it was, with why.
#[test]
fn a_refusal_without_the_sdk_s_class_is_a_runtime_error_saying_why() {
    Python::initialize();
    Python::attach(|python| {
        let no_such_class = python.import("tatolab_sdk_older_than_the_class");
        let refusal = a_refusal_raised_as(
            python,
            no_such_class.map(Bound::into_any),
            "blur",
            "the GPU refused a texture",
            Some("light"),
        );
        assert!(
            refusal.is_instance_of::<PyRuntimeError>(python),
            "{refusal}"
        );
        let raised = refusal.value(python);
        assert_eq!(
            raised.to_string(),
            "frame program \"blur\": the GPU refused a texture"
        );
        let attribute = |name| raised.getattr(name).unwrap().extract::<String>().unwrap();
        assert_eq!(attribute("reason"), "the GPU refused a texture");
        assert_eq!(attribute("refused_resource"), "light");
    });
}

/// Fail-without-fix: raise every failure to reach the class as a refusal, and
/// an interrupt while it is imported is swallowed.
#[test]
fn a_failure_that_is_no_missing_class_is_raised_as_it_is() {
    Python::initialize();
    Python::attach(|python| {
        let raised = a_refusal_raised_as(
            python,
            Err(PyKeyboardInterrupt::new_err("stopped")),
            "blur",
            "the GPU refused a texture",
            None,
        );
        assert!(
            raised.is_instance_of::<PyKeyboardInterrupt>(python),
            "{raised}"
        );
    });
}
