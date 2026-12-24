// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Whether a write of a pixel buffer asks the engine to wait for the GPU's
//! reads of it, as the replies to this helper's lists name those reads: a
//! fake parent answers each list with a scripted reply and records every op
//! it is asked.

use std::sync::Arc;

use pyo3::prelude::*;
use pyo3::types::PyDict;

use super::super::parent_and_surface_share_round_trips::AN_OP_WAITING_ON_THE_GPU_IS_WAITED_ON_AT_MOST;
use super::super::{HelperProcessGpuExchangeClient, copy_pass_wire_entry};
use super::EngineThreadRunningABatch::{EscalateWorker, FrameProgramWorker};
use super::{
    HelperPixelBufferWritesWaitForTheGpuReads, PIXEL_BUFFERS_KEPT_WITH_THEIR_BATCH,
    PixelBufferReadsOfThisHelpersLists,
};

/// A stand-in for the bridge's `request_from_parent`: answers each
/// `declare_frame_program` with the next of `replies`, answers a wait for a
/// pixel buffer's reads, or refuses it where `refuses_waits` says to, and
/// records every op it is asked with the timeout it was asked under.
const SCRIPTED_PARENT_SOURCE: &std::ffi::CStr = c"
class ScriptedParent:
    def __init__(self, replies):
        self.replies = list(replies)
        self.asked = []
        self.refuses_waits = False

    def __call__(self, op, timeout_seconds=None):
        self.asked.append((dict(op), timeout_seconds))
        if op['op'] == 'declare_frame_program':
            return self.replies.pop(0)
        if op['op'] == 'wait_for_the_gpu_reads_of_a_pixel_buffer':
            if self.refuses_waits:
                raise RuntimeError('a write of a pixel buffer waited too long for GPU work')
            return {'handle_id': op['surface_id']}
        raise RuntimeError('the scripted parent was asked ' + op['op'])
";

const PIXEL_BUFFER: &str = "pixel-buffer-filled-by-the-cpu";
const TEXTURE: &str = "texture-copied-into";

/// The reply to a list numbered `batch_number`, naming `pixel_buffers` read
/// after it and `completed_batches` among its completed ones.
fn a_reply<'py>(
    python: Python<'py>,
    batch_number: u64,
    pixel_buffers: &[&str],
    completed_batches: &[u64],
) -> Bound<'py, PyDict> {
    let reply = PyDict::new(python);
    reply.set_item("batch_number", batch_number).unwrap();
    if !pixel_buffers.is_empty() {
        reply
            .set_item("pixel_buffers_read_after_the_reply", pixel_buffers.to_vec())
            .unwrap();
    }
    let completed: Vec<Bound<'py, PyDict>> = completed_batches
        .iter()
        .map(|&completed_batch| {
            let completed = PyDict::new(python);
            completed.set_item("batch_number", completed_batch).unwrap();
            completed
        })
        .collect();
    reply
        .set_item("gpu_times_of_completed_batches", completed)
        .unwrap();
    reply
}

/// A helper whose parent answers its lists with `replies`, and the parent.
struct AHelperCopyingOutOfAPixelBuffer {
    parent: Py<PyAny>,
    client: Arc<HelperProcessGpuExchangeClient>,
}

impl AHelperCopyingOutOfAPixelBuffer {
    fn answered_with(python: Python<'_>, replies: Vec<Bound<'_, PyDict>>) -> Self {
        let parent = PyModule::from_code(
            python,
            SCRIPTED_PARENT_SOURCE,
            c"scripted_parent.py",
            c"scripted_parent",
        )
        .expect("the fake parent's source compiles")
        .getattr("ScriptedParent")
        .expect("the module defines it")
        .call1((replies,))
        .expect("the fake parent constructs")
        .unbind();
        let client = Arc::new(HelperProcessGpuExchangeClient::new(
            parent.clone_ref(python),
            python.None(),
            "pixel-buffer-reads-under-test",
            Err(streamlib_consumer_rhi::ConsumerRhiError::Configuration(
                "no device is named to a test that asks the parent only".to_string(),
            )),
            "helper:pixel-buffer-reads".to_string(),
        ));
        Self { parent, client }
    }

    /// Send the list of a copy out of the pixel buffer into the texture.
    fn copy_out_of_the_pixel_buffer(&self, python: Python<'_>) {
        let copy =
            copy_pass_wire_entry(python, PIXEL_BUFFER, TEXTURE, None).expect("a copy's wire entry");
        self.client
            .run_one_pass(python, &copy)
            .expect("the parent answers the list");
    }

    /// Wait, as a write of the pixel buffer does, for the GPU's reads of it.
    fn write_the_pixel_buffer(&self, python: Python<'_>) -> PyResult<()> {
        HelperPixelBufferWritesWaitForTheGpuReads {
            reads_of_this_helpers_lists: Arc::clone(
                &self.client.pixel_buffer_reads_of_this_helpers_lists,
            ),
            gpu_pool_claim_tables: Arc::clone(&self.client.gpu_pool_claim_tables),
            escalate_request_to_parent: self.parent.clone_ref(python),
        }
        .wait_for_the_reads_of(python, PIXEL_BUFFER)
    }

    fn refuse_the_waits(&self, python: Python<'_>) {
        self.parent
            .bind(python)
            .setattr("refuses_waits", true)
            .expect("the fake parent takes the switch");
    }

    /// Each wait for a pixel buffer's reads the parent was asked, as the
    /// surface id it names and the timeout it was asked under.
    fn waits_asked(&self, python: Python<'_>) -> Vec<(String, Option<f64>)> {
        let asked: Vec<(Bound<'_, PyDict>, Option<f64>)> = self
            .parent
            .bind(python)
            .getattr("asked")
            .expect("the fake parent records what it was asked")
            .extract()
            .expect("each record is an op and a timeout");
        asked
            .into_iter()
            .filter_map(|(op, timeout_seconds)| {
                let field = |name: &str| -> String {
                    op.get_item(name)
                        .expect("the op is a dict")
                        .unwrap_or_else(|| panic!("the op names no {name}"))
                        .extract()
                        .expect("a string")
                };
                (field("op") == "wait_for_the_gpu_reads_of_a_pixel_buffer")
                    .then(|| (field("surface_id"), timeout_seconds))
            })
            .collect()
    }
}

/// A pixel buffer no list of the helper copied out of is written without
/// asking the engine anything.
#[test]
fn a_write_of_a_pixel_buffer_no_list_read_asks_nothing() {
    Python::initialize();
    Python::attach(|python| {
        let helper = AHelperCopyingOutOfAPixelBuffer::answered_with(python, Vec::new());
        helper
            .write_the_pixel_buffer(python)
            .expect("the write goes ahead");
        assert!(helper.waits_asked(python).is_empty());
    });
}

/// A list copying out of the pixel buffer, whose reply names it read after
/// the reply, makes the next write wait for the engine, naming the pixel
/// buffer and waiting past the engine's own bound; the wait answered, a
/// second write asks nothing.
///
/// Mental-revert: note nothing of the reply, and the write asks nothing.
#[test]
fn a_write_of_a_pixel_buffer_a_list_still_reads_waits_for_the_engine_once() {
    Python::initialize();
    Python::attach(|python| {
        let helper = AHelperCopyingOutOfAPixelBuffer::answered_with(
            python,
            vec![a_reply(python, 4, &[PIXEL_BUFFER], &[])],
        );
        helper.copy_out_of_the_pixel_buffer(python);
        helper
            .write_the_pixel_buffer(python)
            .expect("the engine answers the wait");
        helper
            .write_the_pixel_buffer(python)
            .expect("the second write goes ahead");

        assert_eq!(
            helper.waits_asked(python),
            vec![(
                PIXEL_BUFFER.to_string(),
                Some(AN_OP_WAITING_ON_THE_GPU_IS_WAITED_ON_AT_MOST.as_secs_f64())
            )],
        );
    });
}

/// A later reply naming the batch that copied out of the pixel buffer among
/// its completed ones leaves nothing to wait for: the write asks nothing, as
/// each write of a ring of pixel buffers filled in turn does.
///
/// Mental-revert: forget no batch a reply names completed, and the write
/// asks the engine.
#[test]
fn a_write_after_a_reply_names_the_reading_batch_completed_asks_nothing() {
    Python::initialize();
    Python::attach(|python| {
        let helper = AHelperCopyingOutOfAPixelBuffer::answered_with(
            python,
            vec![
                a_reply(python, 4, &[PIXEL_BUFFER], &[]),
                a_reply(python, 5, &["another-pixel-buffer"], &[4]),
            ],
        );
        helper.copy_out_of_the_pixel_buffer(python);
        helper.copy_out_of_the_pixel_buffer(python);
        helper
            .write_the_pixel_buffer(python)
            .expect("the write goes ahead");
        assert!(helper.waits_asked(python).is_empty());
    });
}

/// A batch copying out of the pixel buffer again keeps the write waiting,
/// though the reply naming it names the earlier one completed.
#[test]
fn a_write_after_a_later_batch_reads_the_pixel_buffer_again_still_waits() {
    Python::initialize();
    Python::attach(|python| {
        let helper = AHelperCopyingOutOfAPixelBuffer::answered_with(
            python,
            vec![
                a_reply(python, 4, &[PIXEL_BUFFER], &[]),
                a_reply(python, 5, &[PIXEL_BUFFER], &[4]),
            ],
        );
        helper.copy_out_of_the_pixel_buffer(python);
        helper.copy_out_of_the_pixel_buffer(python);
        helper
            .write_the_pixel_buffer(python)
            .expect("the engine answers the wait");
        assert_eq!(helper.waits_asked(python).len(), 1);
    });
}

/// A reply noted after a later batch's reply that reads the same pixel
/// buffer, as replies to lists sent from two threads may be, leaves the write
/// waiting for the later batch once the earlier one is named completed.
#[test]
fn a_write_still_waits_for_a_later_batch_whose_reply_was_noted_first() {
    Python::initialize();
    Python::attach(|python| {
        let helper = AHelperCopyingOutOfAPixelBuffer::answered_with(
            python,
            vec![
                a_reply(python, 5, &[PIXEL_BUFFER], &[]),
                a_reply(python, 4, &[PIXEL_BUFFER], &[]),
                a_reply(python, 6, &["another-pixel-buffer"], &[4]),
            ],
        );
        helper.copy_out_of_the_pixel_buffer(python);
        helper.copy_out_of_the_pixel_buffer(python);
        helper.copy_out_of_the_pixel_buffer(python);
        helper
            .write_the_pixel_buffer(python)
            .expect("the engine answers the wait");
        assert_eq!(helper.waits_asked(python).len(), 1);
    });
}

/// A wait the engine refuses raises, and the reads are still taken for
/// running: the next write asks again.
#[test]
fn a_refused_wait_raises_and_the_next_write_asks_again() {
    Python::initialize();
    Python::attach(|python| {
        let helper = AHelperCopyingOutOfAPixelBuffer::answered_with(
            python,
            vec![a_reply(python, 4, &[PIXEL_BUFFER], &[])],
        );
        helper.copy_out_of_the_pixel_buffer(python);
        helper.refuse_the_waits(python);
        let refusal = helper
            .write_the_pixel_buffer(python)
            .expect_err("the refused wait raises");
        assert!(
            refusal.to_string().contains("waited too long"),
            "the refusal does not carry the engine's: {refusal}"
        );
        let _ = helper.write_the_pixel_buffer(python);
        assert_eq!(helper.waits_asked(python).len(), 2);
    });
}

/// A list whose round trip raises, refused or given up on, may run on the GPU
/// all the same: a write of the pixel buffer it copies out of waits for the
/// engine, once.
///
/// Mental-revert: leave with the error before anything is noted, and the write
/// asks nothing.
#[test]
fn a_write_after_a_list_whose_round_trip_raised_waits_for_the_engine_once() {
    Python::initialize();
    Python::attach(|python| {
        let helper = AHelperCopyingOutOfAPixelBuffer::answered_with(python, Vec::new());
        let copy =
            copy_pass_wire_entry(python, PIXEL_BUFFER, TEXTURE, None).expect("a copy's wire entry");
        helper
            .client
            .run_one_pass(python, &copy)
            .expect_err("the parent has no reply to answer with");
        for _ in 0..2 {
            helper
                .write_the_pixel_buffer(python)
                .expect("the write goes ahead");
        }
        assert_eq!(helper.waits_asked(python).len(), 1);
    });
}

/// A one-shot list is numbered 5 and a tick 6, both copying out of one pixel
/// buffer, and the tick, submitted first, completes first: the write still
/// waits for the list, whichever answer was noted first, and asks nothing once
/// the list completed too.
///
/// Mental-revert: keep the later-numbered batch alone, and the tick's
/// completion lets the write through while the list still copies.
#[test]
fn a_list_numbered_before_a_tick_that_completed_first_is_still_waited_for() {
    let the_list_first = [(EscalateWorker, 5), (FrameProgramWorker, 6)];
    let the_tick_first = [(FrameProgramWorker, 6), (EscalateWorker, 5)];
    for noted_in_order in [the_list_first, the_tick_first] {
        let reads = PixelBufferReadsOfThisHelpersLists::default();
        for (thread, batch_number) in noted_in_order {
            reads.note_an_answer(
                thread,
                Some(batch_number),
                [],
                vec![PIXEL_BUFFER.to_string()],
            );
        }
        reads.note_an_answer(FrameProgramWorker, None, [6], Vec::new());
        assert!(
            reads.batches_that_may_still_read(PIXEL_BUFFER).is_some(),
            "the list still copies: {noted_in_order:?}"
        );
        reads.note_an_answer(EscalateWorker, None, [5], Vec::new());
        assert_eq!(reads.batches_that_may_still_read(PIXEL_BUFFER), None);
    }
}

/// A wait ends the reads known as it was asked: a batch either thread's answer
/// named while it was waited for keeps the next write waiting.
///
/// Mental-revert: forget the pixel buffer whole once a wait is answered, and
/// the tick noted meanwhile is not waited for.
#[test]
fn a_tick_noted_while_a_wait_for_a_list_runs_is_still_waited_for() {
    let reads = PixelBufferReadsOfThisHelpersLists::default();
    let note = |thread, batch_number| {
        reads.note_an_answer(
            thread,
            Some(batch_number),
            [],
            vec![PIXEL_BUFFER.to_string()],
        );
    };
    note(EscalateWorker, 5);
    let waited_for = reads
        .batches_that_may_still_read(PIXEL_BUFFER)
        .expect("the list still copies");
    note(FrameProgramWorker, 6);
    reads.note_the_reads_waited_for(PIXEL_BUFFER, waited_for);
    let the_tick = reads
        .batches_that_may_still_read(PIXEL_BUFFER)
        .expect("the tick still copies");
    reads.note_the_reads_waited_for(PIXEL_BUFFER, the_tick);
    assert_eq!(reads.batches_that_may_still_read(PIXEL_BUFFER), None);
}

/// Past the pixel buffers kept, one not kept may be one let go of, so its
/// write waits until a batch of the same thread numbered at or past the latest
/// let go of completed; the other thread's completing ends nothing.
///
/// Mental-revert: forget that a pixel buffer was let go of, and the write of
/// the first asks nothing while its batch may still read it. Or never forget
/// it, and every write of one not kept asks for good.
#[test]
fn a_pixel_buffer_not_kept_waits_until_the_batches_let_go_of_completed() {
    let reads = PixelBufferReadsOfThisHelpersLists::default();
    let kept = PIXEL_BUFFERS_KEPT_WITH_THEIR_BATCH as u64;
    let note_a_tick = |batch_number: u64| {
        reads.note_an_answer(
            FrameProgramWorker,
            Some(batch_number),
            [],
            vec![format!("pixel-buffer-{batch_number}")],
        );
    };
    let the_first_may_be_read = || {
        reads
            .batches_that_may_still_read("pixel-buffer-0")
            .is_some()
    };
    (0..kept).for_each(note_a_tick);
    assert_eq!(reads.batches_that_may_still_read("never-read"), None);

    (kept..kept + 2).for_each(note_a_tick);
    assert_eq!(
        reads.pixel_buffers_kept(),
        PIXEL_BUFFERS_KEPT_WITH_THEIR_BATCH
    );
    assert!(the_first_may_be_read());
    reads.note_an_answer(FrameProgramWorker, None, [0], Vec::new());
    assert!(the_first_may_be_read(), "tick 1 was let go of too");
    reads.note_an_answer(EscalateWorker, None, [kept + 2], Vec::new());
    assert!(the_first_may_be_read(), "a list completing ends no tick");
    reads.note_an_answer(FrameProgramWorker, None, [1], Vec::new());
    assert!(!the_first_may_be_read());
}

/// A one-shot list of nothing is named completed by its own reply while the
/// list before it still copies: a write still waits, until a reply names the
/// list that copied.
///
/// Mental-revert: count a reply's own batch among those completed, and the
/// empty list lets the write through.
#[test]
fn an_empty_list_named_completed_by_its_own_reply_ends_no_earlier_read() {
    Python::initialize();
    Python::attach(|python| {
        for (completed_in_the_empty_lists_reply, waits) in [(vec![5], 1), (vec![4, 5], 0)] {
            let helper = AHelperCopyingOutOfAPixelBuffer::answered_with(
                python,
                vec![
                    a_reply(python, 4, &[PIXEL_BUFFER], &[]),
                    a_reply(python, 5, &[], &completed_in_the_empty_lists_reply),
                ],
            );
            helper.copy_out_of_the_pixel_buffer(python);
            helper.copy_out_of_the_pixel_buffer(python);
            helper
                .write_the_pixel_buffer(python)
                .expect("the write goes ahead");
            assert_eq!(
                helper.waits_asked(python).len(),
                waits,
                "completed: {completed_in_the_empty_lists_reply:?}"
            );
        }
    });
}

/// A one-shot list of nothing named completed by its own reply ends no read of
/// a pixel buffer let go of either.
///
/// Mental-revert: count a reply's own batch among those completed, and the
/// write of the first pixel buffer asks nothing.
#[test]
fn an_empty_list_named_completed_by_its_own_reply_ends_no_read_let_go_of() {
    let reads = PixelBufferReadsOfThisHelpersLists::default();
    let past_those_kept = PIXEL_BUFFERS_KEPT_WITH_THEIR_BATCH as u64 + 1;
    for batch_number in 0..past_those_kept {
        reads.note_an_answer(
            EscalateWorker,
            Some(batch_number),
            [],
            vec![format!("pixel-buffer-{batch_number}")],
        );
    }
    reads.note_an_answer(
        EscalateWorker,
        Some(past_those_kept),
        [past_those_kept],
        Vec::new(),
    );
    for surface_id in ["pixel-buffer-0", "pixel-buffer-1"] {
        assert!(
            reads.batches_that_may_still_read(surface_id).is_some(),
            "{surface_id} may still be read"
        );
    }
}

/// A run no answer named the reads of, noted while a write waits for another
/// such run, is waited for by the next write.
///
/// Red with both noted as one batch: the first wait ends the second run's reads
/// too, and the next write goes ahead while the GPU may still copy.
#[test]
fn a_second_unanswered_run_noted_during_a_wait_is_still_waited_for() {
    let reads = PixelBufferReadsOfThisHelpersLists::default();
    let an_unanswered_run = || {
        reads.note_a_run_no_answer_named_the_reads_of(
            FrameProgramWorker,
            vec![PIXEL_BUFFER.to_string()],
        );
    };
    an_unanswered_run();
    let waited_for = reads
        .batches_that_may_still_read(PIXEL_BUFFER)
        .expect("the first run may read it");
    an_unanswered_run();
    reads.note_the_reads_waited_for(PIXEL_BUFFER, waited_for);

    let still_read = reads
        .batches_that_may_still_read(PIXEL_BUFFER)
        .expect("the second run may still read it");
    reads.note_the_reads_waited_for(PIXEL_BUFFER, still_read);
    assert!(reads.batches_that_may_still_read(PIXEL_BUFFER).is_none());
}
