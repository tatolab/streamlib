<!-- claude-projects-attribution: {"github_login":"tato123"} -->
_Requested by **Jonathan** · [project thread](https://claude.ai/code/project/chan_015fwti3Hi7QxFstBM5EuxUC?thread=cmsg_015fwti3Hi7QxFstBM5EuxUCQT1RVQ3BASi4QjTEUgWbf2)_

## What changed

A graphics batch that only reads a storage buffer shared with a helper process now returns at its submit on Linux. Until now it waited for the GPU. Scene Render's frame pass reads one such buffer, its face points, so it waited on nearly every frame.

### 1. The engine knows which storage buffers a shader writes

Each stage's SPIR-V is read for storage buffers marked `NonWritable`. A graphics kernel keeps the result on each binding as `written_by_the_shaders`, which is false only when every stage using the buffer leaves it unwritten.

### 2. A batch that only reads shared storage buffers returns at its submit (Linux)

- A batch that writes one still waits, and so does one binding a tensor its helper may be writing.
- The helper's existing tracker of geometry buffers the GPU still reads now covers these storage buffers too. There is no second tracker.

### 3. A helper never rewrites a buffer the GPU still reads

- A new escalate op, `order_a_storage_buffer_rewrite`, marks where a rewrite begins and ends. The begin is answered once every submitted batch of that helper's that reads a shared storage buffer has completed. Jonathan approved the op.
- **The rule is conservative.** The engine can't see CUDA writes. A batch that binds a tensor with a writable DLPack capsule out waits, whether or not anything writes to it.
- A tensor's CUDA writes are ordered on the device before it is let go of: at its close, and when it is dropped without one. A drop makes no round trip over the bridge, because it can run in a garbage collector's finalizer on the bridge's own reader thread.
- A helper's claim on a pool frame counts as holding it, as a check-out does, including during the moment its pool tests the slot for reuse.

### 4. Two CodeRabbit minors from #4347

- A frame program draw's binding refuses a number, as patched bytes name their per-frame value.
- The Scene test that waits for measured frames stops waiting once the runtime has exited.

## Limits

- **Linux only.** On macOS a batch binding a shared storage buffer still waits. The Mac code is type-checked and linted on Linux; nothing has run on a Mac.
- **CUDA graph capture.** The sync that orders a tensor's writes covers the whole device. CUDA can refuse it while a thread captures a graph, and it can invalidate that capture. Closing a writable tensor already does this on main; this PR adds the same sync at a drop without a close. Filed as TAT-1143.
- **One handle, two threads.** A thread that dispatches with a tensor handle while another thread closes that same handle doesn't order the tensor's writes itself.
- **Not covered by a test:** real CUDA writes still running during a drop. The tests check the order of the steps taken, on a real GPU. This GPU also lacks shader stores from draw stages, so a draw that writes a storage buffer is tested at the unit level, with no GPU draw.

## Found along the way

- TAT-1144: a texture freed after the Python interpreter is gone can abort the helper. This PR fixes the same problem for tensors.
- TAT-1145: a frame another process has just claimed can be refused for one tick. Already on main.

Part of TAT-1115.

## Effect

Batches over a run, counted before the last two review rounds, whose fixes are to rewrites and releases:

| Scene | Returned at submit / waited, with this PR | On main |
|---|---|---|
| Fifty materials, orbiting camera | 1513 / 45 | 94 / 1491 |
| Stepped pictures | 121 / 0 | 24 / 103 |

Face points, camera card, resize and hundred-frames runs waited 0 times with this PR.

## How it was tested

@@VERIFICATION@@

**Each new test fails without its fix.** For this round's 15 fixes, each was undone on its own and its test failed. Eight of those need a real GPU and ran on the rig's RTX 3090.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
