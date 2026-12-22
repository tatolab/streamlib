<!-- claude-projects-attribution: {"github_login":"tato123"} -->
_Requested by **Jonathan** · [project thread](https://claude.ai/code/project/chan_015fwti3Hi7QxFstBM5EuxUC?thread=cmsg_015fwti3Hi7QxFstBM5EuxUCQT1RVQ3BASi4QjTEUgWbf2)_

## What changed

A retained frame program can now import a tensor storage buffer per frame, as well as a texture or a pixel buffer. Scene Render's face points need this: they arrive as a pooled `float32 [478, 3]` tensor, and without it every new set of points re-declares the program.

- **Wire.**
  - New kind `EscalateRequestImportedKind::StorageBuffer`. Its format is the element type.
  - New field `shape` on `EscalateRequestImportedPerFrame`. It is `serde(default)` and skipped when empty, so existing texture and pixel-buffer messages are unchanged.
  - A round-trip vector carries `"shape":[478,3]`.
- **Engine, declaration.**
  - The slot is known as a tensor storage buffer of that layout.
  - A usage may be named only by a texture, and a shape only by a storage buffer.
  - A storage-buffer binding takes the slot. Every place that takes a texture (sampled binding, storage image, color or depth target) refuses it at declare, naming its element type.
- **Engine, per-tick claim.**
  - The claim checks that the frame named is a tensor storage buffer of exactly the slot's layout: element type, shape and size.
  - It compares in place, under the parent-wide buffer map's lock, with no clone.
  - A texture, another element type or another shape is refused as `ImportedFrameOfAnotherShape`, naming the import.
  - Without this check a shorter tensor would be claimed and read out of bounds on the GPU.
- **Engine, buffer map.** The parent-wide buffer map records the tensor layout of each tensor storage buffer a helper acquires. This extends the existing map rather than adding a parallel table.
- **Wheel.**
  - `declaration.imported(name, "storage_buffer", dtype, shape=…)` declares the slot.
  - Naming it again in another element type or shape is refused, naming both shapes. This is the same compatibility check the slot's kind already went through.
  - `import_frame` takes the `TensorGpuAttribute` a read returned. The class is recognized, not duck-typed. A frame of none of the accepted kinds is refused, naming all four.
- **Craftsmanship.**
  - `TensorElementType::parse_wire_name` is private to its module.
  - One usage refusal and one shape refusal.
  - One parent-wide map insert.
  - Test helpers shared in `retained_frame_program_under_test`.

Part of TAT-1091 (step 6b). Production +256/−83; tests +625/−103.

## How it was tested

Each new test was red without its fix:

| Test | Red without the fix |
|---|---|
| GPU: a dispatch reads an imported `float32` tensor each tick | refused at declare, or as another shape when no layout is recorded |
| GPU: a claim of a texture, an `int32` tensor, or a `[64]` tensor into a slot declared `[128]` | claimed and run |
| `a_storage_buffer_is_taken_by_a_storage_buffer_alone` (unit) | the texture places take it |
| declare-time refusals: usage on a non-texture, shape on a non-storage-buffer, empty shape, unknown dtype | accepted |
| wire round trip and spelling of `storage_buffer` with `shape` | unknown kind or field |
| wheel: `import_frame` with a real `TensorGpuAttribute`; a `SimpleNamespace` with `surface_id` refused; the refusal lists all four kinds | duck-typed accept; old message |
| wheel: `a_storage_buffer_slot_named_again_in_another_shape_is_refused_naming_both` | the second naming accepted |

**Results on 58482a48a:**
- **Gates:** fmt, CI's two clippy invocations, `cargo xtask check-all-source-gates` and `scripts/run-structure-lints.sh` all pass.
- **CI's three nextest profiles,** run with CI's `TEST_BUILD_SELECTION` on bundled lavapipe:
  - `ci`: 5100/5100
  - `ci-synchronization-validation`: 3519/3519
  - `ci-the-validation-layer-reports-an-error`: 2/2
  - `check_hardware_test_skip_lines.py`: passes
- **Three rig sweeps** (RTX 3090): 3519/3519 each (`ci-synchronization-validation`).
- **Runtime tests** on a freshly built runtime under sync validation: 61/61 across `test_frame_program.py` 6/6, stepped pictures 1/1, picture read before drawn 1/1, kernel dispatch batch 8/8, color grade 1/1, compute kernel 16/16, OCIO 2/2, texture ring producer 5/5, mesh draw 2/2, graphics kernel 19/19.
- **Python suites:** wheel 375 passed (stubtest clean), Core Nodes 334 passed.

Evidence: [test-evidence.txt](https://gh-artifact.tatolab.com/streamlib/tat-1091/step6b/test-evidence.txt) · [sweeps-summary.txt](https://gh-artifact.tatolab.com/streamlib/tat-1091/step6b/sweeps-summary.txt) · [mbox](https://gh-artifact.tatolab.com/streamlib/tat-1091/step6b/tat-1091-step6b.mbox)

## Notes for the owner

- Both reviews approve. The shape check was added in review, at the coordinator's call, because an out-of-bounds GPU read is a safety bug and 6b introduces the path.
- No selector work was added here. Step 6c's GPU test shows that an imported storage buffer already works as a selector candidate on a storage-buffer binding.
- The wire `shape` field means a new wheel against an old engine is refused (`deny_unknown_fields`), as with any wire addition in this lockstep pair.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
