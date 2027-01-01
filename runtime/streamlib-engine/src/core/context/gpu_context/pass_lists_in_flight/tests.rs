// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::a_batch_only_reading_a_shared_storage_buffer_returns_at_its_submit_on;
#[cfg(unix)]
use super::{LoweredBoundStorageBuffer, a_bound_storage_buffer_needs_the_batchs_wait};
use crate::core::context::GpuContext;
#[cfg(unix)]
use crate::core::context::StorageBufferAllocationFlavor;
#[cfg(unix)]
use crate::core::context::gpu_context::pass_declaration::{
    AccessUsage, StorageAccess, storage_access_of_a_graphics_binding,
};
#[cfg(unix)]
use crate::core::rhi::{GraphicsBindingSpec, GraphicsShaderStageFlags, TensorStorageBufferLayout};

/// Linux and macOS, whose helpers order each rewrite of a tensor after the
/// reads of it, answer a batch only reading a storage buffer another process
/// may import at its submit; every other platform waits.
#[test]
fn linux_and_macos_answer_a_batch_only_reading_a_shared_storage_buffer_at_its_submit() {
    for platform in ["linux", "macos"] {
        assert!(
            a_batch_only_reading_a_shared_storage_buffer_returns_at_its_submit_on(platform),
            "{platform} waits for a batch only reading a shared storage buffer"
        );
    }
    assert!(
        !a_batch_only_reading_a_shared_storage_buffer_returns_at_its_submit_on("windows"),
        "Windows answers a batch only reading a shared storage buffer at its submit"
    );
}

/// A storage buffer another process may import, bound at binding 0 of a
/// draw, as the kernel's reconciled `spec` declares it: the access the draw
/// declares, and the buffer as its raster pass is lowered.
#[cfg(unix)]
fn a_shared_storage_buffer_bound_as(
    spec: &GraphicsBindingSpec,
) -> (StorageAccess, LoweredBoundStorageBuffer) {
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
    let access = storage_access_of_a_graphics_binding(Some(spec));
    let lowered = LoweredBoundStorageBuffer::of_the_access(
        &shared,
        AccessUsage::StorageBuffer { binding: 0, access },
    );
    (access, lowered)
}

/// A draw binding a shared storage buffer its shaders may write declares it
/// read and written, its pass is lowered with it written, and its batch waits
/// before its reply even where a batch only reading one is answered at its
/// submit.
#[cfg(unix)]
#[test]
fn a_draw_binding_a_shared_storage_buffer_its_shaders_write_makes_its_batch_wait() {
    let written = GraphicsBindingSpec::storage_buffer(0, GraphicsShaderStageFlags::FRAGMENT);
    assert!(written.written_by_the_shaders());

    let (access, lowered) = a_shared_storage_buffer_bound_as(&written);

    assert_eq!(
        access,
        StorageAccess::ReadWrite,
        "a binding its shaders may write is declared read alone"
    );
    assert!(
        lowered.written,
        "a binding its shaders may write is lowered as unwritten"
    );
    assert!(
        a_bound_storage_buffer_needs_the_batchs_wait(&lowered, true),
        "a batch whose draw may write a shared storage buffer is answered at its submit"
    );
}

/// A draw binding a shared storage buffer its shaders never write declares it
/// read alone, its pass is lowered with it unwritten, and its batch waits only
/// where a batch only reading one is not answered at its submit.
#[cfg(unix)]
#[test]
fn a_draw_binding_a_shared_storage_buffer_its_shaders_never_write_waits_only_off_linux_and_macos() {
    let never_written = GraphicsBindingSpec {
        written_by_the_shaders: false,
        ..GraphicsBindingSpec::storage_buffer(0, GraphicsShaderStageFlags::FRAGMENT)
    };

    let (access, lowered) = a_shared_storage_buffer_bound_as(&never_written);

    assert_eq!(access, StorageAccess::Read);
    assert!(!lowered.written);
    assert!(
        !a_bound_storage_buffer_needs_the_batchs_wait(&lowered, true),
        "a batch only reading a shared storage buffer waits where a reading batch is answered \
         at its submit"
    );
    assert!(
        a_bound_storage_buffer_needs_the_batchs_wait(&lowered, false),
        "a batch only reading a shared storage buffer is answered at its submit where a reading \
         batch is not"
    );
}

/// Fail-without-fix: name the times in the list's order, and a pass that ran
/// earlier than the list holds it takes another's time.
#[test]
fn a_pass_recorded_out_of_the_lists_order_keeps_its_own_time() {
    let names = ["first", "second", "third"].map(str::to_owned);
    let timed = super::gpu_times_of_a_pass_list::each_pass_with_its_time(
        &names,
        &[0, 2, 1],
        [10, 30, 20].map(std::time::Duration::from_micros).to_vec(),
    );
    let named: Vec<(usize, &str, u128)> = timed
        .iter()
        .map(|pass| (pass.place, pass.name.as_str(), pass.time.as_micros()))
        .collect();
    assert_eq!(
        named,
        [(0, "first", 10), (1, "second", 20), (2, "third", 30)]
    );
}

/// A recorder handed back with a recording ended and never submitted times the
/// next list it records, however many passes that one times.
///
/// Fail-without-fix: hand it back with the recording as it was, and room for
/// more timed passes is refused as if the recording were still in progress.
#[test]
fn a_recorder_handed_back_unsubmitted_times_a_longer_list_next() {
    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("no GPU — skipping");
        return;
    };
    let mut recorder = gpu
        .an_idle_pass_list_recorder_for(&[], Default::default())
        .expect("a recorder of the pool");
    if !recorder.time_each_recording_on_the_gpu(1).expect("timing") {
        println!("this queue writes no timestamps — skipping");
        return;
    }
    recorder.begin().expect("begin");
    recorder
        .end_to_submit_with_others()
        .expect("the recording ends");
    gpu.hand_a_pass_list_recorder_that_submitted_nothing_back(recorder);

    let mut handed_out_again = gpu
        .an_idle_pass_list_recorder_for(&[], Default::default())
        .expect("the recorder handed back");
    assert!(
        handed_out_again
            .time_each_recording_on_the_gpu(200)
            .expect("room for more timed passes is made")
    );
}
