// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use pyo3::types::PyDict;
use streamlib::sdk::iceoryx2::Iceoryx2Node;

use super::super::tests::helper_plane;
use super::*;

/// Hand `check` what a helper's node's blocks are told to, its board open.
fn with_the_blocks_of_a_helpers_node(
    label: &str,
    check: impl FnOnce(Python<'_>, &Bound<'_, PythonBlocksAndValuesOfThisHelpersNode>),
) {
    Python::initialize();
    Python::attach(|python| {
        let board_name = format!("blocks{}_{label}/loss-counts", std::process::id());
        let _parent_board = Iceoryx2Node::for_this_test_process()
            .create_helper_process_loss_count_board(&board_name, Vec::new(), Vec::new())
            .unwrap();
        let helper = helper_plane();
        helper
            .open_loss_count_board(python, &board_name, Vec::new(), Vec::new(), None)
            .unwrap();
        let told_to = PythonBlocksAndValuesOfThisHelpersNode::new(Py::new(python, helper).unwrap());
        check(python, &Bound::new(python, told_to).unwrap());
    });
}

/// Run `script`, which finds as `sink` what blocks are told to and as `step` a block of it, and
/// give what it left under `result`.
fn run<'py>(
    sink: &Bound<'py, PythonBlocksAndValuesOfThisHelpersNode>,
    step: &Bound<'py, PyAny>,
    script: &std::ffi::CStr,
) -> Option<Bound<'py, PyAny>> {
    let names = PyDict::new(sink.py());
    names.set_item("sink", sink).unwrap();
    names.set_item("step", step).unwrap();
    sink.py()
        .run(script, Some(&names), None)
        .unwrap_or_else(|raised| panic!("{raised}"));
    names.get_item("result").unwrap()
}

fn how_many_are_under_way(step: &Bound<'_, PyAny>) -> usize {
    let step = step.cast::<PythonTimedBlock>().unwrap().get();
    let under_way = step.under_way.lock();
    under_way.others.len() + usize::from(under_way.only.is_some())
}

fn a_step<'py>(sink: &Bound<'py, PythonBlocksAndValuesOfThisHelpersNode>) -> Bound<'py, PyAny> {
    sink.call_method1("timed_block", ("step",)).unwrap()
}

#[test]
fn each_thread_and_async_task_finishes_the_block_it_began_last_on_an_object_they_share() {
    with_the_blocks_of_a_helpers_node("shared", |_, sink| {
        let board = sink.get().board().unwrap();
        let begun_by = |async_task| {
            board.begin_a_block_of_its_node(
                "step".into(),
                WhoseBlockItIs::TheNodesOwnCode,
                async_task,
                &HelperProcessProjectClock,
                false,
            )
        };
        let mut under_way = BlocksUnderWay::default();
        for async_task in [Some(1), None, Some(2), None] {
            under_way.add(begun_by(async_task));
        }

        for (leaves, began) in [
            (None, None),
            (Some(1), Some(1)),
            (None, None),
            (Some(3), Some(2)),
        ] {
            let taken = under_way.take_the_one_begun_last_here(|| leaves).unwrap();
            assert!(
                taken.is_run_here(began),
                "{leaves:?} finishes that of {began:?}"
            );
        }
        assert!(under_way.take_the_one_begun_last_here(|| None).is_none());
    });
}

#[test]
fn a_block_begun_in_an_async_task_is_that_tasks() {
    with_the_blocks_of_a_helpers_node("task", |_, sink| {
        let step = a_step(sink);
        let task = run(
            sink,
            &step,
            cr#"
import asyncio
async def begin():
    step.__enter__()
    return asyncio.current_task()
result = asyncio.run(begin())
"#,
        )
        .unwrap();
        let block = step.cast::<PythonTimedBlock>().unwrap().get();
        let block = block.under_way.lock().only.take().unwrap();
        assert!(block.is_run_here(Some(task.as_ptr() as u64)));
        assert!(!block.is_run_here(None));
    });
}

/// Fail-without-fix: a thread that leaves as another does finds its block gone, and the node fails.
#[test]
fn threads_and_tasks_sharing_one_object_raise_nothing_of_its_own_and_leave_no_block_under_way() {
    with_the_blocks_of_a_helpers_node("many", |_, sink| {
        let step = a_step(sink);
        run(
            sink,
            &step,
            cr#"
import asyncio, sys
from concurrent.futures import ThreadPoolExecutor

def mark():
    for _ in range(2_000):
        with step:
            pass

async def hold(turns, raises):
    with step:
        for _ in range(turns):
            await asyncio.sleep(0)
        if raises:
            raise ValueError("its own")

async def both():
    return await asyncio.gather(hold(1, True), hold(3, False), return_exceptions=True)

before = sys.getswitchinterval()
sys.setswitchinterval(1e-6)
try:
    with ThreadPoolExecutor(4) as threads:
        for marked in [threads.submit(mark) for _ in range(4)]:
            marked.result()
finally:
    sys.setswitchinterval(before)
raised, returned = asyncio.run(both())
assert str(raised) == "its own" and returned is None
step.__enter__()
with ThreadPoolExecutor(1) as another:
    another.submit(step.__exit__, None, None, None).result()
step.__exit__(None, None, None)
"#,
        );
        assert_eq!(how_many_are_under_way(&step), 0);
    });
}

#[test]
fn a_process_told_to_tell_nobody_begins_and_finishes_no_block() {
    with_the_blocks_of_a_helpers_node("nobody", |_, sink| {
        let step = a_step(sink);
        run(
            sink,
            &step,
            c"step.__enter__()\nsink.tell_nobody()\nstep.__exit__(None, None, None)",
        );
        assert_eq!(how_many_are_under_way(&step), 1, "left as it was");
        run(
            sink,
            &step,
            c"with step: sink.report_a_value('people', 1.0)",
        );
        assert_eq!(how_many_are_under_way(&step), 1, "none begun");
    });
}
