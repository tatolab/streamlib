# TAT-1083 measured on main (3f94ff989, TAT-1091 merged)

## Verdict

TAT-1091 already delivered TAT-1083's goal. With no editor view, a steady-state Scene Render frame
makes **one** round trip to the engine: the frame program's tick (the delta over shared memory and
its answer). That is under the issue's "at most two". The output ring slots and the card landings
both travel in that one tick:

- **Outputs** are program exports: `ProgramExport(render_ring / scene_linear_ring / depth_ring)` at
  `packages/tatolab-scene/python/tatolab/scene/scene_render.py:524-525`, declared through
  `declaration.export_of_the_extent` at `scene_render_frame_program.py:363`. Each frame reads its
  slot from the tick's answer through `frame_program.exported(...)` (`scene_render.py:949-955`). That
  call stays in the process once the slot is known (`frame_program/answered.rs:351-423`, then
  `frame_program_round_trips.rs:111-152`).
- **Card landings** are per-tick imports: `ProgramImport` per slot and kind at
  `scene_render_card_images.py:165`, declared through `declaration.imported` at
  `scene_render_frame_program.py:354`. Each frame names the incoming frame's `surface_id` with
  `frame.import_frame` (`scene_render_frame_program.py:451`), and the engine resolves it. The copies
  into the node's own landing textures are `FrameCopy`s under enable flags
  (`scene_render_card_images.py:302-317`). The landing textures are acquired only when a card's
  size changes (`scene_render_card_images.py:239-244`, `copied_into_by_a_frame_program=True`).
- The issue's pointers are out of date. Of the ring acquires, only the **editor view's** is left:
  `editor_ring.next_texture_for_this_frame` at `scene_render.py:690`. Pre-1091 the main frame
  acquired 3 ring slots, at `scene_render.py:883-885` in 29d91d0c2.

## Measurements

The method was `strace` attached to the node's helper processes, plus the engine's own counters.
I added no instrumentation to the tree, and the worktree is unchanged (`git status` is clean).
Each traced frame is cut at its "Scene Render drew a frame" record, and the socket traffic between
two records is counted. The strace runs only count exchanges; the timing numbers come from the
clean runs.

### What one steady frame does, all three scenes

| exchange | kind | per frame |
|---|---|---|
| `sendto` on an iceoryx2 event socket (delta notify) then `recvfrom` on the answer event | **round trip: the tick** | 1 |
| `recvfrom` → EAGAIN on the answer event | non-blocking drain, not an exchange | 1 |
| `sendto` on a second iceoryx2 event socket | one-way: the output publish notifying the linked consumer. Absent in the stress project, which has no consumer | 0-1 |
| `{"rpc":"escalate_request","op":"log"}` on the bridge socket | one-way: the per-frame debug record (`record_each_frame`). The helper reads no answer | 1 |
| any other escalate op, surface-share request, or native-escalate request | none | 0 |

In the stepped scene, a `poll`/`recvfrom` on an inbound iceoryx2 event also wakes the node each
step. That is the scheduler's wake, not a request the frame makes.

| scene | frames tallied | round trips per steady frame | source |
|---|---|---|---|
| stress `virtual-set-1080p` (1080p, no cards) | 479 of 479 in an 8 s window at steady state | 1 | `stress.strace` |
| stepped stand-in (`test_the_frames_after_the_first…`) | last 30 of 51 traced | 1 | `stepped.strace` |
| stand-in with a video playing into its camera card (`test_a_video_playing_into_a_camera_card…`) | last 30 of 129 traced (128 of 129 have the same shape) | 1 | `card.strace` |

The engine's counter agrees. In both clean stress runs,
`bytes_of_the_requests_the_engine_read_from_this_helper` stays flat for every frame after the
re-declaration:

- run 1: 1668 frames at 1794070;
- run 2: 1693 frames at 1744527.

All 4 tests in `tests/project-on-runtime/test_scene_render_frame_program.py` pass on this build,
and they assert the same flat counter.

### A gap in the counter, and a warm-up cost it misses (not steady-state)

In the stepped run, frames 1-20 each made **3 extra round trips** on the **surface-share socket**:
`{"op":"claim_table_of_gpu_pool"}`, one per exported ring. Each answer listed one more pool slot
than the last (85 bytes more), so each ring grew by one slot per frame for about 20 frames. Every
new slot sends `frame_program.exported()` through
`note_and_claim_the_pooled_gpu_frame_a_read_carries_refusing_by_message`
(`sdk/streamlib-python-wheel/src/python_helper_process_pixel_exchange/frame_program_round_trips.rs:115-121`).
From frame 21 on there were none.

`bytes_of_requests_read_from_the_helpers_socket` counts only the bridge socket
(`subprocess_bridge/mod.rs:428-437`), so it cannot see these requests. It also cannot see the
native-escalate socket (`helper_process_native_escalate_channel.rs`). Two consequences:

- The tests' "asks the engine nothing" assertion covers the bridge socket only.
- A PR that counts round trips should count the surface-share socket too.

None of this affects the steady-state verdict.

### Frame CPU time, stress benchmark (RTX 3090, this rig)

"CPU" here is `whole_frame_ms − gpu_wait_ms` per frame record.

| | whole frame median / p99 ms | CPU wait on GPU median ms | CPU off the wait median / p99 ms |
|---|---|---|---|
| main 3f94ff989, run 1 (624 frames) | 10.83 / 17.10 | 6.26 | 4.60 / 10.78 |
| main 3f94ff989, run 2 (623 frames) | 10.83 / 18.29 | 6.13 | 4.71 / 12.03 |
| recorded pre-1091 baseline, `tests/project-on-runtime/stress-projects/rig-baseline-on-main.json` (committed 2026-12-12, same GPU) | 13.49 / 15.47 | 6.19 | ≈7.3 (13.49 − 6.19) |

The median frame's CPU time dropped from about 7.3 ms to about 4.6-4.7 ms, roughly 2.7 ms or 36%,
and the whole-frame median dropped 13.49 → 10.83 ms. Caveat: the "before" is the committed
baseline, not a run I made. Other main changes between 2026-12-12 and 29d91d0c2 are folded into
it. The p99 rose (15.5 → 17-18 ms), and the frame period stays paced at about 16 ms.

On main the submission breaks down (median ms) as:

| stage | median ms |
|---|---|
| pass building | 1.46-1.49 |
| binding resolution | 0.89 |
| recording | 0.38 |
| wire and hand-off | 0.05 |

## Plan

**No build is needed for TAT-1083's stated goal.** What's left, if the owner wants it:

1. **Close TAT-1083 as delivered by TAT-1091.** Carry over the evidence above: 1 round trip per
   steady frame and about 2.7 ms less CPU per frame. If the "before" has to be a measured number
   rather than the committed baseline, build 29d91d0c2 in its own worktree and repeat the strace
   and stress-benchmark commands below. That is about 40 minutes of build time and two GPU runs.
   Statically, pre-1091 code makes at least 4 per frame: 3 ring `acquire_texture` calls at
   `scene_render.py:883-885` plus the pass list at `:983` (29d91d0c2).
2. **Optional follow-up, small (about 0.5-1 day): make the counter see every socket.** Count
   surface-share and native-escalate requests beside `bytes_of_requests_read_from_the_helpers_socket`,
   so "asks the engine nothing" holds for every channel. Extend the existing
   `FrameProgramTickAnswered` field set and the `PassesDrawn` record; no new counter system.
3. **Optional, out of the issue's scope (it says "no editor view"): the editor view.** It still
   makes 2 extra per-frame round trips:
   - `editor_ring.next_texture_for_this_frame` at `scene_render.py:690`;
   - a pass list via `draw_the_passes` at `scene_render.py:691`;
   - plus the pick pass and its readback at `:616-635`, when a pick is new.

   Putting the editor view into the frame program would mean an export for the editor ring and the
   editor passes under an enable flag. That is the same machinery TAT-1091 used, roughly 1-2 days.
   Make it a separate issue if wanted.

## Commands

All of these ran in `~/worktrees/streamlib/tat-1083` with
`CARGO_TARGET_DIR=$PWD/target`. Before each GPU run I waited for
`pgrep -x cargo-nextest` / `pgrep -x stress-benchmar` to come up empty. The one exception is the
straced stress run below.

```
bash scripts/stage_slang_compiler_libraries.sh
cargo xtask build-runtime --release --machine-directories-under-a-test-root
uv build --wheel --out-dir ~/worktrees/t1091-work/tat-1083-sdk-dist sdk/tatolab-sdk   # TMPDIR under ~/worktrees
(cd tests/project-on-runtime && uv sync --frozen)

# clean timing runs (TMPDIR unset)
cargo xtask stress-benchmark virtual-set-1080p --out ~/worktrees/t1091-work/tat-1083-stress/clean-1
cargo xtask stress-benchmark virtual-set-1080p --out ~/worktrees/t1091-work/tat-1083-stress/clean-2
python3 ~/worktrees/t1091-work/tat-1083-strace/cpu_of_frames.py <out>/virtual-set-1080p/tatolabd.log 624

# counter tests
cd tests/project-on-runtime && UV_FIND_LINKS=~/worktrees/t1091-work/tat-1083-sdk-dist \
  .venv/bin/pytest -v test_scene_render_frame_program.py          # 4 passed

# straced runs (attach.sh straces every helper under the run's own tatolabd:
#   strace -f -yy -s 400 -tt -e trace=read,write,readv,writev,sendto,sendmsg,recvfrom,recvmsg,poll,ppoll,epoll_wait,epoll_pwait)
cargo xtask stress-benchmark virtual-set-1080p --warm-up-seconds 40 --out … & attach.sh <xtask pid> stress 45 8
run_straced_test.sh stepped the_frames_after_the_first
run_straced_test.sh card video_playing_into_a_camera_card
python3 per_frame.py <name>.strace 30
```

The scripts are in `~/worktrees/t1091-work/tat-1083-strace/`: `attach.sh`,
`run_straced_test.sh`, `per_frame.py`, `cpu_of_frames.py` and `classify.py`. The two clean runs'
`stress-benchmark.json` files are kept beside them. I deleted the raw traces, logs and run
directories.

## Process notes

- **The straced stress run did not wait for the GPU.** Its start-time `pgrep` found a
  `cargo-nextest` (pid 417258), but the command went on. It only counts exchanges, so the overlap
  does not change its counts. The timing runs both waited and started with the GPU free.
- **Files outside ~/worktrees:**
  - The stress benchmark puts its machine root in `tempfile` under `/tmp`, and its runtime binds
    Unix sockets there. Under `~/worktrees` the socket paths exceed `SUN_LEN`. I tried
    `TMPDIR=~/worktrees/sb` first, and it failed for exactly that reason.
  - So both timing runs used the default `/tmp` root with TMPDIR unset, which I read as the
    approved "tests' default temp dirs" case. Say if you read it otherwise.
  - The failed attempt left a dangling `/tmp/tl-iox2-1000-e7b7ee67854b2f09` symlink, which I
    removed.
  - The pytest runs used the conftest's `/tmp` roots and pytest's default basetemp.
