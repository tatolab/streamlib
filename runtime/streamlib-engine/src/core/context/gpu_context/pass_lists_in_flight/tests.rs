// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::{
    LoweredBoundStorageBuffer,
    a_batch_only_reading_a_shared_storage_buffer_returns_at_its_submit_on,
    a_bound_storage_buffer_needs_the_batchs_wait,
};
use crate::core::context::gpu_context::pass_declaration::{
    AccessUsage, StorageAccess, storage_access_of_a_graphics_binding,
};
use crate::core::context::{GpuContext, StorageBufferAllocationFlavor};
use crate::core::rhi::{GraphicsBindingSpec, GraphicsShaderStageFlags, TensorStorageBufferLayout};

/// Only Linux answers a batch only reading a storage buffer another process
/// may import at its submit; macOS, whose helpers order no rewrite of a
/// tensor after the reads of it, and every other platform wait.
#[test]
fn only_linux_answers_a_batch_only_reading_a_shared_storage_buffer_at_its_submit() {
    assert!(
        a_batch_only_reading_a_shared_storage_buffer_returns_at_its_submit_on("linux"),
        "Linux waits for a batch only reading a shared storage buffer"
    );
    assert!(
        !a_batch_only_reading_a_shared_storage_buffer_returns_at_its_submit_on("macos"),
        "macOS answers a batch only reading a shared storage buffer at its submit, though its \
         helpers order no rewrite of a tensor after the reads of it"
    );
    assert!(
        !a_batch_only_reading_a_shared_storage_buffer_returns_at_its_submit_on("windows"),
        "Windows answers a batch only reading a shared storage buffer at its submit"
    );
}

/// The way one draw's binding of a storage buffer another process may import
/// is classified, from the kernel's reconciled spec through the pass's access
/// and its lowering to whether its batch waits before its reply: a binding
/// the shaders may write is read and written, lowered as written, and makes
/// its batch wait wherever a reading batch is answered at its submit; one the
/// shaders never write is read alone, lowered as unwritten, and waits only
/// where a reading batch is not answered at its submit.
#[test]
fn a_draw_binding_a_shared_storage_buffer_its_shaders_write_makes_its_batch_wait() {
    let gpu = GpuContext::init_for_platform_sync()
        .expect("the rig must produce a GPU context for this test");
    let layout = TensorStorageBufferLayout::from_wire(vec![4], "int32").expect("a tensor layout");
    let shared = gpu
        .acquire_storage_buffer_of_flavor(
            &layout,
            StorageBufferAllocationFlavor::CrossesToAHelperProcess,
        )
        .expect("a storage buffer another process may import");
    assert!(shared.may_cross_a_process());
    let lowered_as_the_spec_declares = |spec: &GraphicsBindingSpec| {
        let access = storage_access_of_a_graphics_binding(Some(spec));
        let lowered = LoweredBoundStorageBuffer::of_the_access(
            &shared,
            AccessUsage::StorageBuffer { binding: 0, access },
        );
        (access, lowered)
    };

    let written = GraphicsBindingSpec::storage_buffer(0, GraphicsShaderStageFlags::FRAGMENT);
    assert!(written.written_by_the_shaders());
    let (written_access, written_lowered) = lowered_as_the_spec_declares(&written);
    let never_written = GraphicsBindingSpec {
        written_by_the_shaders: false,
        ..GraphicsBindingSpec::storage_buffer(0, GraphicsShaderStageFlags::FRAGMENT)
    };
    let (read_access, read_lowered) = lowered_as_the_spec_declares(&never_written);

    assert_eq!(
        written_access,
        StorageAccess::ReadWrite,
        "a binding its shaders may write is declared read alone"
    );
    assert!(
        written_lowered.written,
        "a binding its shaders may write is lowered as unwritten"
    );
    assert!(
        a_bound_storage_buffer_needs_the_batchs_wait(&written_lowered, true),
        "a batch whose draw may write a shared storage buffer is answered at its submit"
    );
    assert_eq!(read_access, StorageAccess::Read);
    assert!(!read_lowered.written);
    assert!(
        !a_bound_storage_buffer_needs_the_batchs_wait(&read_lowered, true),
        "a batch only reading a shared storage buffer waits where a reading batch is answered \
         at its submit"
    );
    assert!(
        a_bound_storage_buffer_needs_the_batchs_wait(&read_lowered, false),
        "a batch only reading a shared storage buffer is answered at its submit where a reading \
         batch is not"
    );
}
