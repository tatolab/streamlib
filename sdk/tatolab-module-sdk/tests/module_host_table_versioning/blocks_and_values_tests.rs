// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The blocks and values a module marks a recording with.

use super::*;

#[test]
fn a_block_ends_once_as_it_drops_marked_failed_where_its_thread_panicked_in_it() {
    let node_host = stood_up_node_host();
    let table = v1_21_table_over(node_host);
    let module_host = unsafe { ModuleHost::from_module_host_table_pointer(&table) }.unwrap();

    {
        let _block = module_host.timed_block("fill the block");
        module_host.report_value("samples waiting", 480.5);
    }
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _block = module_host.timed_block("convert");
        panic!("the module's own failure");
    }));

    assert!(panicked.is_err());
    assert_eq!(
        *node_host.marks.lock().unwrap(),
        [
            "begin fill the block",
            "samples waiting is 480.5",
            "end 12 failed=0",
            "begin convert",
            "end 12 failed=1",
        ]
    );
}
