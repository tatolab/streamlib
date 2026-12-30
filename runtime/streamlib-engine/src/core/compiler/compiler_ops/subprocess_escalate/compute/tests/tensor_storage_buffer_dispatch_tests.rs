// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Compute dispatches over tensor storage buffers: the tensor a batch's passes
//! hand along, the buffer a surface id names, and the ids refused.

use super::*;

/// Elements in the tensor the buffer tests write — enough work groups that
/// pass 2 would overlap pass 1 on the device if no barrier ordered them.
const TENSOR_ELEMENT_COUNT: usize = 1 << 20;

/// A tensor pass 1 has not written reads as this.
const TENSOR_UNWRITTEN_SENTINEL: f32 = -1.0;

/// Pass 1 of the tensor chain: every element takes its own index.
const WRITE_INDEX_PATTERN_SLANG: &str = "\
[[vk::binding(0, 0)]] RWStructuredBuffer<float> index_pattern_tensor;
[numthreads(64, 1, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {
    index_pattern_tensor[invocation.x] = float(invocation.x);
}
";

/// Pass 2 of the tensor chain: every element of pass 1's tensor, doubled.
const DOUBLE_TENSOR_SLANG: &str = "\
[[vk::binding(0, 0)]] StructuredBuffer<float> undoubled_tensor;
[[vk::binding(1, 0)]] RWStructuredBuffer<float> doubled_tensor;
[numthreads(64, 1, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {
    doubled_tensor[invocation.x] = undoubled_tensor[invocation.x] * 2.0;
}
";

/// A HOST_VISIBLE float32 tensor of [`TENSOR_ELEMENT_COUNT`] elements, every
/// one set to [`TENSOR_UNWRITTEN_SENTINEL`].
fn sentinel_filled_tensor_storage_buffer(
    full: &crate::core::context::GpuContextFullAccess,
) -> crate::core::error::Result<crate::core::rhi::Buffer> {
    use crate::core::rhi::{TensorElementType, TensorStorageBufferLayout};
    let layout = TensorStorageBufferLayout::new(
        vec![TENSOR_ELEMENT_COUNT as u64],
        TensorElementType::Float32,
    )?;
    let buffer = full.host_inner().acquire_storage_buffer(&layout)?;
    tensor_values_mut(&buffer).fill(TENSOR_UNWRITTEN_SENTINEL);
    Ok(buffer)
}

/// The mapped elements of a HOST_VISIBLE float32 tensor.
#[allow(
    clippy::mut_from_ref,
    reason = "the tensor's memory is mapped device memory, not borrowed from the buffer"
)]
fn tensor_values_mut(buffer: &crate::core::rhi::Buffer) -> &mut [f32] {
    assert!(
        !buffer.mapped_ptr().is_null(),
        "the test tensor is HOST_VISIBLE"
    );
    // SAFETY: a HOST_VISIBLE storage buffer is persistently mapped for its
    // lifetime, and every test reads it only after the dispatch's fence wait.
    unsafe {
        std::slice::from_raw_parts_mut(
            buffer.mapped_ptr() as *mut f32,
            buffer.byte_size() as usize / std::mem::size_of::<f32>(),
        )
    }
}

fn assert_every_element_is(values: &[f32], expected: impl Fn(usize) -> f32, what: &str) {
    for (index, value) in values.iter().enumerate() {
        assert_eq!(*value, expected(index), "element {index} of {what}");
    }
}

/// The batch recorder's buffer barrier: pass 2 reads what pass 1 wrote to one
/// tensor, inside one recording.
///
/// Built on `GpuContext` directly rather than through the escalate op, so it
/// needs no surface-id map and runs on every device the engine opens. A driver
/// that happens to finish pass 1 first reads back correctly with no barrier at
/// all, so under `STREAMLIB_VULKAN_SYNC_VALIDATION=1` the layer's error count
/// is the discriminating check: a missing barrier is a read-after-write hazard.
#[test]
fn a_later_pass_in_a_batch_reads_the_tensor_an_earlier_pass_wrote() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("batched tensor chain: no GPU — skipping");
        return;
    };
    let validation_counts_before = sandbox
        .host_inner()
        .device()
        .inner
        .validation_layer_message_counts();
    let write_index_pattern = register_slang_kernel(&sandbox, WRITE_INDEX_PATTERN_SLANG);
    let double_tensor = register_slang_kernel(&sandbox, DOUBLE_TENSOR_SLANG);

    let (index_pattern_tensor, doubled_tensor) = sandbox
        .escalate(|full| {
            let index_pattern_tensor = sentinel_filled_tensor_storage_buffer(full)?;
            let doubled_tensor = sentinel_filled_tensor_storage_buffer(full)?;
            let kernel = |kernel_id: &str| {
                full.compute_kernel_by_id(kernel_id)
                    .expect("the kernel just registered")
            };
            let group_count_x = (TENSOR_ELEMENT_COUNT / 64) as u32;
            let recording = [
                BatchedComputeKernelDispatch {
                    name: None,
                    kernel: kernel(&write_index_pattern),
                    bindings: vec![BatchedComputeKernelDispatchBinding {
                        binding: 0,
                        surface_bound_resource: SurfaceBoundKernelBindingResource::StorageBuffer(
                            index_pattern_tensor.clone(),
                        ),
                    }],
                    push_constants: Vec::new(),
                    group_count_x,
                    group_count_y: 1,
                    group_count_z: 1,
                },
                BatchedComputeKernelDispatch {
                    name: None,
                    kernel: kernel(&double_tensor),
                    bindings: vec![
                        BatchedComputeKernelDispatchBinding {
                            binding: 0,
                            surface_bound_resource:
                                SurfaceBoundKernelBindingResource::StorageBuffer(
                                    index_pattern_tensor.clone(),
                                ),
                        },
                        BatchedComputeKernelDispatchBinding {
                            binding: 1,
                            surface_bound_resource:
                                SurfaceBoundKernelBindingResource::StorageBuffer(
                                    doubled_tensor.clone(),
                                ),
                        },
                    ],
                    push_constants: Vec::new(),
                    group_count_x,
                    group_count_y: 1,
                    group_count_z: 1,
                },
            ];
            full.dispatch_compute_kernel_batch(&recording)?;
            Ok((index_pattern_tensor, doubled_tensor))
        })
        .expect("the two-pass tensor chain runs");

    assert_every_element_is(
        tensor_values_mut(&doubled_tensor),
        |index| index as f32 * 2.0,
        "the doubled tensor — pass 2 must have read pass 1's writes, not the sentinel",
    );
    assert_every_element_is(
        tensor_values_mut(&index_pattern_tensor),
        |index| index as f32,
        "the index-pattern tensor — pass 1's own output",
    );
    if let Some(validation_counts_before) = validation_counts_before {
        let validation_counts_after = sandbox
            .host_inner()
            .device()
            .inner
            .validation_layer_message_counts()
            .expect("the messenger stays installed for the whole test");
        assert_eq!(
            validation_counts_after.error_count, validation_counts_before.error_count,
            "the two-pass tensor chain raised a validation error — under synchronization \
             validation, a missing buffer barrier between the passes"
        );
    }
}

/// Register a HOST_VISIBLE tensor in the parent-wide map under `surface_id`, as
/// the escalate acquire registers a helper's — mappable, so the test reads the
/// dispatch's writes back without a copy.
fn registered_sentinel_filled_tensor(
    sandbox: &GpuContextLimitedAccess,
    surface_id: &str,
) -> crate::core::rhi::Buffer {
    sandbox
        .escalate(|full| {
            let tensor = sentinel_filled_tensor_storage_buffer(full)?;
            full.host_inner()
                .register_buffer_in_the_parent_wide_map(surface_id, tensor.clone());
            Ok(tensor)
        })
        .expect("a registered tensor")
}

fn write_index_pattern_into(
    sandbox: &GpuContextLimitedAccess,
    kernel_id: &str,
    surface_id: &str,
) -> EscalateResponse {
    run_one_dispatch(
        sandbox,
        "run-tensor".to_string(),
        OneDispatchUnderTest {
            bindings: vec![DispatchBindingUnderTest {
                kind: EscalateComputeBindingKind::StorageBuffer,
                name: "index_pattern_tensor".to_string(),
                target_id: surface_id.to_string(),
            }],
            group_count_x: (TENSOR_ELEMENT_COUNT / 64) as u32,
            group_count_y: 1,
            group_count_z: 1,
            kernel_id: kernel_id.to_string(),
            push_constants_hex: String::new(),
            request_id: "run-tensor".to_string(),
        },
    )
}

/// A dispatch names a tensor storage buffer by its surface id, the parent-wide
/// map resolves it, and the kernel's writes land in that buffer.
#[test]
fn a_dispatch_writes_the_tensor_storage_buffer_its_surface_id_names() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("tensor by id: no GPU — skipping");
        return;
    };
    let kernel_id = register_slang_kernel(&sandbox, WRITE_INDEX_PATTERN_SLANG);
    let surface_id = format!("tensor-by-id-{}", uuid::Uuid::new_v4().simple());
    let tensor = registered_sentinel_filled_tensor(&sandbox, &surface_id);
    assert_every_element_is(
        tensor_values_mut(&tensor),
        |_| TENSOR_UNWRITTEN_SENTINEL,
        "the tensor before any dispatch",
    );

    let response = write_index_pattern_into(&sandbox, &kernel_id, &surface_id);
    assert!(
        matches!(response, EscalateResponse::Ok(_)),
        "a dispatch binding a tensor by id failed: {response:?}"
    );
    assert_every_element_is(
        tensor_values_mut(&tensor),
        |index| index as f32,
        "the tensor the dispatch named by id",
    );
    sandbox
        .host_inner()
        .unregister_buffer_from_the_parent_wide_map(&surface_id);
}

/// A published tensor id whose slot has been recycled is refused by name, and
/// nothing is written into the slot's current tensor.
#[test]
fn a_retired_tensor_frame_id_is_refused_and_writes_nothing() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("retired tensor id: no GPU — skipping");
        return;
    };
    let kernel_id = register_slang_kernel(&sandbox, WRITE_INDEX_PATTERN_SLANG);
    let pool_slot = format!("tensor-slot-{}", uuid::Uuid::new_v4().simple());
    let tensor = registered_sentinel_filled_tensor(&sandbox, &pool_slot);
    sandbox
        .host_inner()
        .lease_aware_pool_minted_frame_generations()
        .held_for_a_hand_off()
        .retire_every_published_frame_of_slot(&pool_slot, 7);

    let message = refusal_message(write_index_pattern_into(
        &sandbox,
        &kernel_id,
        &format!("{pool_slot}#3"),
    ));
    assert!(
        message.contains("`index_pattern_tensor`") && message.contains("generation 3"),
        "must name the binding and the retired generation, got: {message}"
    );
    assert_every_element_is(
        tensor_values_mut(&tensor),
        |_| TENSOR_UNWRITTEN_SENTINEL,
        "the slot's current tensor after a refused dispatch",
    );

    let response = write_index_pattern_into(&sandbox, &kernel_id, &format!("{pool_slot}#7"));
    assert!(
        matches!(response, EscalateResponse::Ok(_)),
        "the slot's current generation binds: {response:?}"
    );
    sandbox
        .host_inner()
        .unregister_buffer_from_the_parent_wide_map(&pool_slot);
    sandbox
        .host_inner()
        .lease_aware_pool_minted_frame_generations()
        .forget_slot(&pool_slot);
}

/// An id with no tensor behind it refuses naming the binding, rather than
/// binding whatever the descriptor last held.
#[test]
fn a_surface_id_with_no_tensor_behind_it_is_refused_naming_the_binding() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("unknown tensor id: no GPU — skipping");
        return;
    };
    let kernel_id = register_slang_kernel(&sandbox, WRITE_INDEX_PATTERN_SLANG);
    let message = refusal_message(write_index_pattern_into(
        &sandbox,
        &kernel_id,
        "no-tensor-here",
    ));
    assert!(
        message.contains("`index_pattern_tensor` names surface \"no-tensor-here\"")
            && message.contains("cannot resolve to a tensor storage buffer"),
        "must name the binding and the id, got: {message}"
    );
}

/// One dispatch reading one tensor through two storage bindings: each element
/// of the sum is the tensor's element read through both.
const SUM_OF_TWO_READS_OF_ONE_TENSOR_SLANG: &str = "\
[[vk::binding(0, 0)]] StructuredBuffer<float> first_read_of_the_tensor;
[[vk::binding(1, 0)]] StructuredBuffer<float> second_read_of_the_tensor;
[[vk::binding(2, 0)]] RWStructuredBuffer<float> sum_of_both_reads;
[numthreads(64, 1, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {
    sum_of_both_reads[invocation.x] =
        first_read_of_the_tensor[invocation.x] + second_read_of_the_tensor[invocation.x];
}
";

/// A dispatch binding one storage buffer at two bindings runs, as the shader
/// node evaluator binds one upstream pixel buffer to two inputs of one node:
/// two storage accesses of one buffer in one pass are one storage access.
///
/// Mental-revert: refusing two storage accesses of one subresource in one
/// pass refuses this dispatch as writing the buffer twice.
#[test]
fn a_dispatch_reads_one_tensor_through_two_bindings() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("one tensor at two bindings: no GPU — skipping");
        return;
    };
    let sum_of_two_reads = register_slang_kernel(&sandbox, SUM_OF_TWO_READS_OF_ONE_TENSOR_SLANG);
    let sum_tensor = sandbox
        .escalate(|full| {
            let read_tensor = sentinel_filled_tensor_storage_buffer(full)?;
            for (index, value) in tensor_values_mut(&read_tensor).iter_mut().enumerate() {
                *value = index as f32;
            }
            let sum_tensor = sentinel_filled_tensor_storage_buffer(full)?;
            let storage_buffer_binding = |binding: u32, buffer: &crate::core::rhi::Buffer| {
                BatchedComputeKernelDispatchBinding {
                    binding,
                    surface_bound_resource: SurfaceBoundKernelBindingResource::StorageBuffer(
                        buffer.clone(),
                    ),
                }
            };
            full.dispatch_compute_kernel_batch(&[BatchedComputeKernelDispatch {
                name: None,
                kernel: full
                    .compute_kernel_by_id(&sum_of_two_reads)
                    .expect("the kernel just registered"),
                bindings: vec![
                    storage_buffer_binding(0, &read_tensor),
                    storage_buffer_binding(1, &read_tensor),
                    storage_buffer_binding(2, &sum_tensor),
                ],
                push_constants: Vec::new(),
                group_count_x: (TENSOR_ELEMENT_COUNT / 64) as u32,
                group_count_y: 1,
                group_count_z: 1,
            }])?;
            Ok(sum_tensor)
        })
        .expect("a dispatch reading one tensor through two bindings runs");
    assert_every_element_is(
        tensor_values_mut(&sum_tensor),
        |index| index as f32 * 2.0,
        "the sum of the tensor read through both bindings",
    );
}

/// A wire request naming one tensor's surface id at two bindings runs, each
/// binding reading the one tensor.
///
/// Mental-revert: refusing two storage accesses of one subresource in one
/// pass refuses the request as writing the tensor twice.
#[test]
fn a_request_binds_one_tensor_surface_at_two_bindings() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("one tensor id at two bindings: no GPU — skipping");
        return;
    };
    let kernel_id = register_slang_kernel(&sandbox, SUM_OF_TWO_READS_OF_ONE_TENSOR_SLANG);
    let read_surface_id = format!("tensor-read-twice-{}", uuid::Uuid::new_v4().simple());
    let sum_surface_id = format!("tensor-sum-{}", uuid::Uuid::new_v4().simple());
    let read_tensor = registered_sentinel_filled_tensor(&sandbox, &read_surface_id);
    for (index, value) in tensor_values_mut(&read_tensor).iter_mut().enumerate() {
        *value = index as f32;
    }
    let sum_tensor = registered_sentinel_filled_tensor(&sandbox, &sum_surface_id);

    let response = run_one_dispatch(
        &sandbox,
        "run-read-twice".to_string(),
        OneDispatchUnderTest {
            bindings: supplied(&[
                (
                    "first_read_of_the_tensor",
                    EscalateComputeBindingKind::StorageBuffer,
                    &read_surface_id,
                ),
                (
                    "second_read_of_the_tensor",
                    EscalateComputeBindingKind::StorageBuffer,
                    &read_surface_id,
                ),
                (
                    "sum_of_both_reads",
                    EscalateComputeBindingKind::StorageBuffer,
                    &sum_surface_id,
                ),
            ]),
            group_count_x: (TENSOR_ELEMENT_COUNT / 64) as u32,
            group_count_y: 1,
            group_count_z: 1,
            kernel_id,
            push_constants_hex: String::new(),
            request_id: "run-read-twice".to_string(),
        },
    );
    assert!(
        matches!(response, EscalateResponse::Ok(_)),
        "a request binding one tensor at two bindings failed: {response:?}"
    );
    assert_every_element_is(
        tensor_values_mut(&sum_tensor),
        |index| index as f32 * 2.0,
        "the sum of the tensor its surface id names, read through both bindings",
    );
    for surface_id in [&read_surface_id, &sum_surface_id] {
        sandbox
            .host_inner()
            .unregister_buffer_from_the_parent_wide_map(surface_id);
    }
}

/// A dispatch writing a tensor storage buffer, which carries no completion
/// value its readers could wait on, is answered only once the GPU has run it:
/// held back on the GPU, its wait runs out and it is refused, and once let go
/// the tensor holds what it wrote as soon as it is answered.
///
/// Mental-revert: hand a dispatch's storage-buffer write to its readers at its
/// submit, and the dispatch held back is answered before the GPU wrote the
/// tensor.
#[cfg(target_os = "linux")]
#[test]
fn a_dispatch_writing_a_tensor_is_answered_only_once_the_gpu_has_run_it() {
    use super::super::super::gpu_held_back_by_a_test_fixture::GpuLetGoOnDrop;
    use crate::vulkan::rhi::HostVulkanTimelineSemaphore;
    use std::sync::Arc;

    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a dispatch writing a tensor held back: no GPU — skipping");
        return;
    };
    let kernel_id = register_slang_kernel(&sandbox, WRITE_INDEX_PATTERN_SLANG);
    let surface_id = format!("tensor-held-back-{}", uuid::Uuid::new_v4().simple());
    let tensor = registered_sentinel_filled_tensor(&sandbox, &surface_id);

    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
    let gate = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    sandbox
        .host_inner()
        .hold_every_compute_batch_back_until(Arc::clone(&gate), 1);
    let gpu = GpuLetGoOnDrop::holding_back(&host_device, &gate);
    sandbox
        .host_inner()
        .wait_on_a_batchs_submission_at_most(Some(std::time::Duration::from_millis(200)));
    let while_held_back = write_index_pattern_into(&sandbox, &kernel_id, &surface_id);
    sandbox
        .host_inner()
        .wait_on_a_batchs_submission_at_most(None);
    gpu.let_go();
    gpu.drain();
    match while_held_back {
        EscalateResponse::Err(refusal) => assert!(
            refusal.message.contains("for GPU work it depends on"),
            "the dispatch held back was refused for another reason: {}",
            refusal.message
        ),
        handed_off => {
            panic!("the dispatch was answered before the GPU wrote the tensor: {handed_off:?}")
        }
    }

    tensor_values_mut(&tensor).fill(TENSOR_UNWRITTEN_SENTINEL);
    let once_let_go = write_index_pattern_into(&sandbox, &kernel_id, &surface_id);
    assert!(
        matches!(once_let_go, EscalateResponse::Ok(_)),
        "{once_let_go:?}"
    );
    assert_every_element_is(
        tensor_values_mut(&tensor),
        |index| index as f32,
        "the tensor as soon as the dispatch was answered",
    );
    sandbox
        .host_inner()
        .unregister_buffer_from_the_parent_wide_map(&surface_id);
}
