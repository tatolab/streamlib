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

/// Past the pixel buffers kept, one not kept may be one let go of, so its
/// write waits, whatever batches complete since; before, it asks nothing.
///
/// Mental-revert: forget that a pixel buffer was let go of, and the write of
/// the first asks nothing while its batch may still read it.
#[test]
fn a_pixel_buffer_not_kept_waits_once_any_was_let_go_of() {
    let reads = PixelBufferReadsOfThisHelpersLists::default();
    let latest = PIXEL_BUFFERS_KEPT_WITH_THEIR_BATCH as u64;
    let note_a_batch = |batch_number: u64| {
        reads.note_a_reply(
            Some(batch_number),
            [],
            vec![format!("pixel-buffer-{batch_number}")],
        );
    };
    (0..latest).for_each(note_a_batch);
    assert_eq!(reads.batch_still_reading("never-read"), None);

    note_a_batch(latest);
    assert_eq!(
        reads.pixel_buffers_kept(),
        PIXEL_BUFFERS_KEPT_WITH_THEIR_BATCH
    );
    assert_eq!(reads.batch_still_reading("pixel-buffer-0"), Some(0));
    reads.note_a_reply(None, [latest], Vec::new());
    assert_eq!(reads.batch_still_reading("pixel-buffer-0"), Some(0));
}
