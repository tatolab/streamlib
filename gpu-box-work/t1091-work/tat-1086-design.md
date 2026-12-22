# TAT-1086 design: the stress benchmark gates every pull request on the rig

Read-only research on `~/worktrees/streamlib/t1091s6afix2` (8ba4f396e, on top of 4d1585e21;
`origin/main` is now 760a829db). I built nothing, ran no GPU work, and changed no checkout.
Inputs: TAT-1086 and its 2026-12-16 scope comment, TAT-1128, the TAT-1083 and TAT-1084
measurement notes, and the rig workflow's run history (`gh run list`).

## Summary

- **The benchmark is ready to reuse.** `cargo xtask stress-benchmark all` already stages, runs and
  summarizes every scene. Four things are missing:
  - a comparator;
  - a baseline format that can be compared (the committed one is stale and keyed by random ids);
  - the program epoch in the frame record;
  - a settle step for scenes whose kernels take minutes to become ready.
- **The rig job:** a second job in `examples-on-the-gpu-rig.yml`, building a **release** unit
  (the existing job builds debug). Expect about 15-25 min per PR on top of today's 8-11 min.
- **What to gate on:** medians and ratios at about 10-15% tolerance, p99 frame period only at a
  loose 25% plus 1 ms, and p99 CPU wait not at all. Run a failing scene twice more and gate on the
  median of the three runs. Calibrate on 5 runs of main before the gate is required.
- **29d91d0c2:** capture its baseline once and commit it. Do not build the old commit on every PR.
- **Two conflicts to resolve before the gate is required:**
  1. 29d91d0c2 is **not** pre-milestone-2. Every milestone-2 issue (TAT-1077 to TAT-1081) is
     already an ancestor of it; it is the commit before TAT-1091's Scene Render switch.
  2. On today's main, both new scenes would fail the epoch check: the moving camera because of
     the arena overflow, and the moving cubes because TAT-1128 is not done (it is in Backlog).
     They have to land as report-only and be switched to gated by the issues that fix them.

---

## 1. The benchmark today

**Entry point.** `xtask/src/main.rs:601-605,754`, then `stress_benchmark::run` (`xtask/src/stress_benchmark/mod.rs:87-145`).

**Arguments** (`mod.rs:58-85`):
- the scene name or `all`;
- `--seconds 10` and `--warm-up-seconds 20`;
- `--runtime-unit target/tatolab-runtime`;
- `--print-each-frame`;
- `--out target/stress-benchmark`.

**Flow, per scene** (`run_one_stress_project`, `mod.rs:451-570`):
1. **Stage** (`staging/mod.rs:61-121`):
   - write the comp as `comps/main.comp.json`;
   - copy `examples/virtual-set/scenes` and give the instanced prop a sidecar;
   - write a project file whose UUID is a v5 of the scene's name;
   - write a pyproject that takes `tatolab-sdk` and the node distributions from **this checkout**,
     with `reinstall-package` for each one, so every stage rebuilds `tatolab-scene` and its native
     part (`staging/mod.rs:155-158`).
2. **Start the runtime.** `tatolabd` starts under a `tempfile` machine root in `/tmp` on a free
   loopback port, with log rotation off (`mod.rs:183-249`). The command refuses a unit without
   the test-root marker (`mod.rs:149-161`). It does **not** check the unit's build profile.
3. **Open and wait.** `tatolab open --dir`, then wait until every Scene Render has a frame
   record, then until every node is Running and Healthy (`mod.rs:472-519`, cap 1800 s).
4. **Warm up, then measure.** Sleep `warm_up`; take the newest record's `host_ts` as the window
   start; sleep `seconds`; wait until a record lands past the window end (`mod.rs:520-539`).
5. **Re-check and tear down.** Re-check health, then `tatolab rm`, then SIGINT `tatolabd`
   (`mod.rs:540-555`, `Drop` at `424-449`).
6. **Read the results.** Read `project.jsonl` whole and refuse a rotated log (`mod.rs:557-569`,
   `616-632`). Write `frames.tsv` and, when a model ran, `trace.json`.

**Records read.** The message is `"Scene Render drew a frame"` (`records/mod.rs:216`).
- **Where it is written:** Scene Render writes it at debug level when `record_each_frame` is set or
  a camera plays (`packages/tatolab-scene/python/tatolab/scene/scene_render_timings.py:127-163`).
- **Fields parsed** (`records/mod.rs:222-267`):
  - `frame_period_ms`, `whole_frame_ms`, `cpu_ms_through_the_submit`, `gpu_wait_ms` and `gpu_ms`;
  - the eight submission-split parts;
  - the submission span.
- **Fields written but not parsed:** `bytes_the_engine_read_from_this_helper`,
  `bytes_of_the_requests_the_engine_read_from_this_helper` and `time_code`.

**JSON output.** Per scene, `StressProjectMeasurement` (`measurement/mod.rs:87-106`):
- `stress_project` and `device` (parsed from the `tatolabd` log, `mod.rs:600-612`);
- `measured_seconds`;
- `scene_render_gpu_busy_share`: the sum of `gpu_ms` in the window over the window's wall time;
- `frames_in_flight`, which is **hard-coded to 1** (`measurement/mod.rs:17,135`), although
  milestone 2 claims batches return at the submit. This field is stale and must not be gated;
- `inference_overlap`;
- `scene_renders[]`, each with:
  - `node_run_id` and `frames`;
  - `frame_period`, `cpu_wait` (from `gpu_wait_ms`), `cpu_through_the_submit`, `whole_frame` and
    `gpu_time`, each a {median, p99, worst} spread;
  - `gaps`, counted over 1.5 × 16 ms = 24 ms (`measurement/mod.rs:14`,
    `render_score/moving_clip/mod.rs:180`);
  - `submission_split[]`.

  Scene Renders are keyed and sorted by `node_run_id` (`measurement/mod.rs:119-131`).

`all` also writes the combined array at `<out>/stress-benchmark.json` (`mod.rs:138-142`).

**Scenes** (`tests/project-on-runtime/stress-projects/`, every one with a still camera and
`record_each_frame: true`):

| comp | nodes |
|---|---|
| `virtual-set-1080p` | Scene, SceneRender 1920x1080 |
| `virtual-set-4k` | Scene, SceneRender 4K |
| `two-scene-renders` | Scene, 2 × SceneRender |
| `virtual-set-instanced` | Scene, Instances (5000 vases), SceneRender |
| `virtual-set-with-a-depth-model` | Scene, SceneRender, TestPatternSource, EstimateDepth |
| `virtual-set-with-segmentation-and-depth` | the above plus SegmentBodyParts |

**`rig-baseline-on-main.json`.** Committed in ae9dcd8c6 (2026-12-12, TAT-1076) and described as
"before any change to the batch wait". It is unusable as a comparator input as it stands:
- it uses the **old field name** `project`, not `stress_project`;
- it has no `submission_split` and no `inference_overlap`;
- it **lacks `virtual-set-with-segmentation-and-depth`**;
- it records neither the commit, the build profile nor the driver;
- it is keyed by `node_run_id`, which is random on every run, so `two-scene-renders`' two renders
  cannot be matched across runs (their order in the file is the sort order of random ids);
- it is one run, not a median.

The stress xtask and the comps are byte-identical between 29d91d0c2 and HEAD
(`git diff --stat 29d91d0c2 HEAD -- xtask/src/stress_benchmark tests/project-on-runtime/stress-projects`
is empty), so today's command runs unchanged on the old tree.

## 2. The rig workflow

`.github/workflows/examples-on-the-gpu-rig.yml`:

- **Triggers** (`:14-20`): `pull_request` to main, `push` to main and `workflow_dispatch`.
  Concurrency is one group per PR, and a newer push cancels the older run (`:23-25`). A fork's PR
  is skipped (`:45-48`).
- **Runner:** `[self-hosted, linux, x64, tatolab-gpu-rig]`, the owner's RTX 3090 box, running as
  the owner (`:49`). There is one runner, so jobs serialize. Nothing stops the owner's or agents'
  local GPU work from overlapping a run.
- **Steps:**
  1. checkout with `clean: false`, so `target/` persists;
  2. `git clean -ffd`, then rustup, Slang and CEF;
  3. **`cargo xtask build-runtime --machine-directories-under-a-test-root`, a debug unit**
     (`:84-85`);
  4. engine GPU tests under synchronization validation (`:96-104`);
  5. the deliberate validation error, then the skip-line check;
  6. the sdk wheel and `uv sync --frozen`;
  7. the frame-ordering pytest;
  8. `test_every_shipped_example_plays.py`;
  9. an annotation step that prints a `::notice`/`::error` with the outcome (`:171-193`).
- **Permissions:** `contents: read` only, so it **cannot comment on a PR** today. Results reach
  the PR only as a checks annotation.
- **Duration** (last 30 runs): green runs take **7.6-11.7 min**. In PR run 49840143105:
  - build 91 s;
  - engine GPU tests 283 s;
  - examples 120 s.

  The failing runs of 2026-12-15/16 took 37-88 min, because the examples step hung for up to
  1879 s.

**How a stress job fits.** Make it a separate job, `stress-benchmark`, on the same runner with
`needs: every-example-plays`, so it never shares the GPU with the suite and runs only once the
build is sane.
- **Build a release unit** (`cargo xtask build-runtime --release
  --machine-directories-under-a-test-root`). Both profiles write the same
  `target/tatolab-runtime` (`xtask/src/build_runtime/mod.rs:57`), so each job re-lays the unit.
  Cargo's release artifacts stay cached in `target/release`. Incremental release builds should be
  minutes; a cold one was about 40 min (TAT-1083's note).
- **Check that the GPU is idle first.** Have `nvidia-smi --query-compute-apps` show no foreign
  process. When it does, report "GPU shared, not gated" rather than fail.
- **Run, then compare.** `cargo xtask stress-benchmark all --out "$RUNNER_TEMP/stress"`, then the
  comparator against both baselines.
- **Post the results:**
  - write the Markdown table to `$GITHUB_STEP_SUMMARY`;
  - update a sticky PR comment with `gh pr comment --edit-last`, falling back to creating one;
  - keep the `::error` annotation for failures;
  - grant `pull-requests: write` at **job** level only. The fork guard already keeps outside code
    off a job with a write token.
- **On push to main:** run, upload the JSON as an artifact for the trend, and never gate.

**Added time per PR (estimate, not measured):**
- release build: 2-8 min incremental;
- per scene: stage, `uv` sync with the `tatolab-scene` reinstall, first draw, 20 s warm-up, 10 s
  measured and teardown, about 1-2 min;
- model scenes: more, while their weights load;
- each 50-material scene: about 2.5-3 min, since it needs 90-100 s for its 12 MaterialX kernels
  (TAT-1084).

Eight scenes take about **12-18 min**, and re-runs of a failing scene add about 2 min each. Total:
about **15-25 min per PR**, making a green rig run about 25-35 min.

Optional saving: stage and sync one venv for all scenes, since they share `tatolab-scene`.

## 3. Noise: what is stable enough to gate

Comparable runs of `virtual-set-1080p` on the rig:
- runs 1 and 2 are the same commit (3f94ff989, TAT-1083);
- run 3 is f2f6bae87 (TAT-1084), with one engine fix between.

| metric (1080p) | run 1 | run 2 | run 3 | spread | Dec-12 baseline |
|---|---|---|---|---|---|
| frames in 10 s | 624 | 623 | 621 | 0.5% | 625 |
| frame period median ms | 15.99 | 16.03 | 16.04 | 0.3% (paced at the 16 ms interval) | 16.06 |
| **frame period p99 ms** | 17.18 | 18.50 | 20.67 | **20%** | 16.90 |
| CPU wait median ms | 6.26 | 6.13 | 6.00 | 4% | 6.19 |
| **CPU wait p99 ms** | 6.41 | 6.69 | 7.94 | **24%** | 6.50 |
| GPU time median ms | 6.18 | 6.01 | 5.88 | 5% | 6.07 |
| CPU wait / GPU time (medians) | 1.014 | 1.021 | 1.021 | 0.7% | 1.019 |
| CPU off the wait, median whole − median wait, ms | 4.57 | 4.70 | 5.36 | 3% same commit, 17% across | 7.30 |
| pass building median ms | 1.46 | 1.49 | 1.64 | 12% | – |
| GPU busy share | 0.386 | 0.375 | 0.372 | 4% | 0.381 |

Further evidence:
- **p99 CPU wait is noisy inside one run.** In the baseline's `two-scene-renders`, two identical
  renders in the **same** run differ: CPU wait p99 is 7.28 vs 13.12 ms, and GPU p99 is 6.99 vs
  11.27 ms.
- **The wait-to-GPU ratio is stable across very different scenes:** 1.013-1.035 on
  29d91d0c2, the 50-material what-if, 1080p and 4K.
- **Whole frame may hide a real regression.** It moved 10.83, 10.83, 11.36, then 13.71 ms on
  4d1585e21 (TAT-1084, one run). That is +26%, possibly a regression from 0c20b8767 (charging the
  arena once per pass). It is the kind of change the gate should flag, and worth one confirming run.

**Recommendation** (compare the medians over runs where a scene is re-run):

| gated metric | tolerance (fail when worse than) | why |
|---|---|---|
| frames in the window (throughput) | baseline × 0.90 | 0.5% spread. It catches any scene that drops below its pace, like the moving-camera 26.5 → 15.9 fps |
| frame period p99 | baseline × 1.25 + 1 ms | 20% spread on three runs. The issue asks for p99; only a loose bound is honest |
| frame period median (GPU-bound scenes: 4K, instanced, 50 materials) | baseline × 1.10 | tracks GPU time; paced scenes sit at 16 ms |
| CPU wait per frame, **median** | baseline × 1.10 + 0.5 ms | 4% spread |
| CPU wait / GPU time, ratio of medians | baseline + 0.05 absolute | 0.7% spread; the direct measure of pipelining's gain |
| CPU off the wait per frame, median of per-frame `whole_frame − gpu_wait` | baseline × 1.15 + 0.5 ms | 3% within a commit; it is the CPU-cost regression signal |
| program epoch | see §5 | – |

**Report only, never gate:**
- p99 and worst CPU wait, and worst anything;
- gaps (a count that follows p99);
- GPU busy share, whose direction is ambiguous on paced scenes;
- `frames_in_flight` (hard-coded);
- the submission split, which is reported for diagnosis.

**Guarding against flakes:**
- any gated metric past tolerance re-runs that scene twice, and the gate reads the median of the
  three runs;
- the absolute floors keep a sub-millisecond metric from failing on noise.

These tolerances rest on **three runs of one scene**. A calibration step must run `all` five
times on main and set each tolerance to at least 1.5 × the observed max−min spread, keeping the
values above as floors. The PR states which metrics are ratios: CPU wait is gated both as a
median and as wait/GPU; p99 frame period is gated only loosely.

## 4. The 29d91d0c2 comparison

**Correct the premise with the owner first.** 29d91d0c2 (2026-12-16, PR #4339) already contains
every TAT-1077/1078/1079/1080/1081 commit (milestone 2) and 29 of TAT-1091's commits (checked with
`git merge-base --is-ancestor`). It is the main **before TAT-1091's Scene Render frame program**
(abca74474/3f94ff989), so pre-milestone-3. The real pre-milestone-2 reference is the Dec-12
`rig-baseline-on-main.json`. It disagrees with 29d91d0c2 on 1080p: whole frame 13.49 vs 17.54 ms,
frames 625 vs 534. The design works the same for either commit; only the label and the commit
change.

**Options:**
- **A. Build the old commit on every PR.** It cancels rig drift, since both run in the same
  session. But it doubles the stress time (another 12-18 min), and keeping a second release
  target and worktree on the runner costs a cold build of about 40 min whenever the cache is lost.
  Too expensive per PR.
- **B. Capture once and commit** `rig-baseline-before-milestone-3.json` (or `-29d91d0c2.json`),
  in the same format as the main baseline. **Recommended.**
  - **Capturing:** a `workflow_dispatch` job, or the owner on the rig, runs the **new** xtask
    against an old tree, so the JSON format is current while the measured code is old.
  - **The flag that needs:** `--checkout <dir>`. The scenes, packages and runtime unit are
    currently taken from `crate::workspace_root()` (`stress_benchmark/mod.rs:88`,
    `staging/mod.rs:66-84`, `:137`), and the flag points all three at the old worktree.
  - **New scenes:** copy the scene comps into the old tree, which is how TAT-1084 ran the
    50-material and orbit comps on 29d91d0c2.
  - **Reuse:** `~/worktrees/streamlib/tat-1084-before` is already at 29d91d0c2 with a release unit
    and the 50-material comps.
  - **Provenance in the file:** commit, device, driver version, profile, date and runs.
  - **The comparator** warns, and does not gate against this file, when the rig's driver differs
    from the recorded one. Recapture on a driver change.
  - **A new scene** needs one more old-tree capture. If none is captured yet, it is reported as
    "no pre-milestone baseline".

## 5. The epoch

**It does not reach the records today.** The epoch lives in the wheel: `PythonFrameProgram.epoch`
(`sdk/streamlib-python-wheel/src/python_node_context/frame_program/mod.rs:335-343`), typed at
`sdk/tatolab-sdk/tatolab/sdk/_frame_program_protocol.py:474-477`.
- **The Python side:** Scene Render holds it as `SceneFrameProgram._program`
  (`packages/tatolab-scene/python/tatolab/scene/scene_render_frame_program.py:307-353`).
  - It re-declares only when `structure_of(plan)` changes (`:331-334`).
  - It is created once per node (`scene_render.py:520`) and run at `scene_render.py:915`.
- **The engine side:** it numbers epochs in `frame_programs_of_one_helper.rs:341-343`. It logs
  `"a frame program is retained"` at **debug** level through `tracing` (`:391-396`), which goes to
  `tatolabd`'s stdout, not `project.jsonl`, and depends on the log filter.

TAT-1084 got its counts from a temporary `program_epoch` attribute in the frame record
(`~/worktrees/t1091-work/tat-1084-work/evidence/epochs-and-counters.txt`).

**Seam (smallest, one system):**
1. `SceneFrameProgram.epoch` returns `self._program.epoch`, or `None` before the first
   declaration.
2. `EachFrameRecorded.published` takes it, and the record carries `frame_program_epoch`
   (`scene_render_timings.py:127-163`, call site `scene_render.py:824-826`).
3. `FrameRecord` gains `frame_program_epoch: Option<u64>` (`records/mod.rs:222-267`).
4. `SceneRenderMeasurement` gains `frame_program: Option<{ first_epoch, last_epoch,
   rises_in_window, frames }>`, which is `None` when no record carries the epoch (pass-list builds
   such as 29d91d0c2).

**The check reads** the in-window records of each Scene Render in `host_ts` order and counts the
frames whose epoch is above the previous frame's.
- **Fail** when `rises_in_window * 2 > frames`, that is, re-declared on more than half the
  frames. This catches "every frame" and near-every-frame cases. Example: the moving-camera
  50-material scene on 4d1585e21 had 1148 epochs over 1148 frames.
- **Report** any rise at all. A still scene should show 0 rises after settling; for example,
  1080p is flat at epoch 2 for 1605 frames.

**Settling.** The still 50-material scene goes from epoch 1 to 2 only when its MaterialX kernels
are ready, after about 60-100 s. With the default 20 s warm-up, that rise and the cheaper
pre-material frames fall inside the window.
- **Add a settle step after the warm-up:** wait until no frame record's epoch has risen for 5 s,
  capped at `--settle-seconds 150`.
- **If the cap expires**, measure anyway; the epoch check then fails a scene that never settles.
- **Also give per-scene minimum warm-ups** in a small committed manifest (below), because the
  epoch can sit flat at 1 while kernels are still being built.

## 6. Updating the baseline deliberately

1. **Format v2** for `rig-baseline-on-main.json` (and the 29d91d0c2 file):
   - `{ captured_at_commit, device, driver, build_profile: "release", runs, scenes: { <name>: … } }`;
   - each scene holds its gated metrics as medians over `runs` (3 or 5);
   - Scene Renders are keyed by **position in the comp**, by their node name, never by
     `node_run_id`. That needs the node's name in the record, or else take the worst Scene Render
     per metric for a project;
   - each scene also holds `gated: bool` and an optional `report_only_until: "TAT-n"`.
2. **One command writes it:** `cargo xtask stress-benchmark all --runs 3 --write-baseline <path>`.
   - It refuses a debug unit, which needs a profile marker in the unit or a check of the binaries.
   - It refuses a dirty tree, and refuses to run when the GPU is shared.
3. **The gate reads the base branch's copy**, via `git show origin/<base>:<path>`, never the PR's
   own, so a PR cannot loosen its own gate.
4. **A source gate script** (beside `scripts/ci/check_hardware_test_skip_lines.py`) fails a PR
   that changes either baseline file together with anything outside
   `tests/project-on-runtime/stress-projects/`. It also requires the file's `reason` field to be
   non-empty.

   A baseline change is therefore always a separate PR, which carries the numbers and the reason
   and is reviewed on its own. When a change is meant to make the engine slower, it lands as two
   PRs: first the baseline update, then the change.
5. **CODEOWNERS** (`.github/CODEOWNERS`, already used for lint files): add
   `/tests/project-on-runtime/stress-projects/rig-baseline-*.json @tato123`, so GitHub requests
   the owner's review. Whether that blocks merge depends on branch protection, so this step needs
   the owner's call.

## 7. Plan: test-first, in order

**Step 0. Decisions for the owner (blocking).**
- Is 29d91d0c2 the reference commit, given it is post-milestone-2?
- Do the moving-camera and moving-cubes scenes land report-only until their fixes?
- Does the owner want CODEOWNERS on the baselines?

**Step 1. The epoch in the record (Python plus xtask parse).**
- *Tests first:*
  - a `scene_render_timings` unit test that the record carries `frame_program_epoch`;
  - an extension of the existing `test_scene_render_frame_program.py` asserting a flat epoch;
  - an xtask `records/tests.rs` case parsing it;
  - `measurement/tests.rs` cases: rises counted, rises on most frames fails, a missing epoch is
    `None`.
- *Seams:* `scene_render_frame_program.py:307`, `scene_render_timings.py:127`,
  `records/mod.rs:222`, `measurement/mod.rs:67`.

**Step 2. Measurement additions.**
- `cpu_off_the_wait` as a spread of per-frame `whole_frame_ms − gpu_wait_ms`;
- `cpu_wait_over_gpu_time`;
- each Scene Render named or positioned;
- the unit's build profile recorded, refusing debug when writing a baseline;
- `frames_in_flight` dropped, or marked as not measured.
- *Tests* in `measurement/tests.rs` with synthetic records.

**Step 3. The settle step and `--runs N`.**
- Settle until the epoch is flat (capped), honoring the per-scene minimum warm-up from a manifest,
  `stress-projects/stress-set.json`: `{ scene: { min_warm_up_seconds, gated, report_only_until } }`.
- Pick the median across runs.
- *Tests:* a pure function over a record series that decides "settled"; a median-of-runs merge.

**Step 4. The comparator** (`stress_benchmark/verdict/mod.rs`, a pure function).
- `verdict(measured, baseline, tolerances) -> Vec<Finding>`, with each finding marked pass, fail,
  report-only or no-baseline.
- It reads baseline v2, refuses an unknown version, and renders the Markdown table.
- `cargo xtask stress-benchmark … --compare-against <a.json> --compare-against <b.json>` exits
  non-zero on any gated fail.
- *Tests come first:* fixture JSONs for each tolerance edge, the floor behavior, a scene with no
  baseline entry, a driver mismatch warning, and a report-only scene.

**Step 5. Re-run on a failure.** For each failing scene, measure twice more and recompute on the
median of three. *Test:* a pure decision function.

**Step 6. The new scenes.**
- `virtual-set-50-materials-orbit.comp.json` (127 KB, already made, in
  `~/worktrees/streamlib/tat-1083/.../stress-projects/`, untracked) goes in **report-only until**
  the arena layout fix: TAT-1084's option B, the engine laying a shared value out once. On main
  today it re-declares every frame and fails.
- A moving-cubes scene needs TAT-1128 (Backlog). Today only the camera plays time samples
  (`scene_render_time_samples.py:1-60`); a prim moves only through `prim_inputs`, which re-lays
  the stage and re-declares every frame. So either author it now with time-sampled cube
  transforms, report-only until TAT-1128, or let TAT-1128 add it.
- Commit the generator, `write_50_materials_comp.py`, as an xtask or test helper only if the owner
  wants 120 KB comps regenerable; otherwise commit the JSON.
- `staging/tests.rs` already covers staging; add a case that every manifest scene has a comp and
  that every comp is in the manifest.

**Step 7. Capture the baselines (rig, GPU, by the owner or a sanctioned session).**
- Calibrate: run `all` five times on main and set the tolerances.
- Write `rig-baseline-on-main.json` (v2, 3 runs) at the merge base.
- Write the 29d91d0c2 file with `--checkout ~/worktrees/streamlib/tat-1084-before` after adding
  the `--checkout` flag in step 4 (or a step of its own).

**Step 8. The workflow job.**
- Release build, GPU-idle check, run, compare against both baselines, then the summary, the
  sticky comment (with `pull-requests: write` at job level) and the annotation.
- `continue-on-error: true` for the first week, then required.
- Add the baseline-change gate script, and test it with its own `test_*.py`, matching
  `scripts/ci/test_check_hardware_test_skip_lines.py`.

**Step 9. Prove it.** A throwaway branch adds a 5 ms sleep in Scene Render's frame, and the job
must fail it, naming CPU off the wait. Revert it and the job passes. Put both run links in the PR.

**Risks:**
- **Noise on a shared desktop rig.** Agents and the owner run GPU work outside CI. Mitigate with
  the idle check, the re-runs and the floors. False failures would erode trust fast.
- **Runtime per PR.** 15-25 min more on a single runner serializes every PR. Running only when the
  diff touches `runtime/`, `sdk/`, `packages/` or `xtask/` would help; the issue says "runtime
  pull requests", which supports that filter.
- **Debug/release collision on `target/tatolab-runtime`.** Each job re-lays the unit, and the
  benchmark must refuse a debug unit.
- **Drift in the frozen 29d91d0c2 baseline** (driver or OS updates). Record the driver and warn.
- **Known-failing scenes on main.** If the orbit and moving-cubes scenes are gated before their
  fixes, every PR fails. They must stay report-only, flipped by the fixing issue.
- **Python edits land in the measured path.** The new frame-record field is one dict entry, and
  the record is sent only when recording.
- **Possible live regression.** 1080p whole frame was 13.71 ms on 4d1585e21 against 10.83 ms on
  3f94ff989. Confirm during calibration, so the first baseline does not bless it silently.
- **`uv` reinstalls `tatolab-scene` on every stage.** That is a time cost, and a correctness trap
  with the shared `CARGO_TARGET_DIR` `_native` clash TAT-1084 hit. CI uses the checkout's own
  `target/`, so it is not exposed, but local captures are.

**Size:** about 3-4 days of engineering plus about half a day of rig time (calibration and both
captures):
- step 1: 0.5 d;
- steps 2-3: 1 d;
- steps 4-5: 1 d;
- step 6: 0.25 d;
- steps 7-9: 1 d plus rig time.

The PR is large but mostly xtask with unit tests. Split it if wanted:
- **(a)** steps 1-5, the xtask and the record;
- **(b)** steps 6-8, the scenes, baselines and workflow.

## Part 2 carry-over (from PR 4345 review, 2026-12-16)
Verify each, fold the real ones test-first into part 2:
- CodeRabbit 4952284519, measurement/mod.rs:153-154: first-draw order from the full records, not only in-window frames; regression case excluding startup frames.
- 4952284529, mod.rs:222: write the two aggregate outputs atomically (temp file + rename).
- 4952284541, results/mod.rs:116: failure text containing a fence line breaks the comment's Markdown.
- 4952284552, staging/mod.rs:74: resolve relative target directories before passing them to package builds.
- Additional: inference-overlap labels and trace rows use raw run ids beside the ordinal Scene Render headings (measurement/mod.rs:86, inference_overlap/mod.rs:131).
- After 4345 merges: check its first real job run (gh on runner, PR comment posted, artifact uploaded); fix anything broken.
- 4345's first live run (49887229709): gh, the PR comment and the measurement work on the runner.
- Gate must cope with a shared GPU (desktop Chrome gpu-process seen during the run): a shared GPU is "inconclusive, re-run", never a fail, or compare only against a baseline taken under the same condition. Don't assume an idle desktop.
- The redeclaration check must pass cleanly when epochs are missing ("–" until TAT-1084 lands).
- Jonathan's display is 144 Hz G-Sync; the benchmark has no display. Never call the 16 ms period a display cap. Add an unpaced max-fps column or a headroom column (budget minus whole frame) so the report shows real speed, not the pacing.
- 60 fps source: Scene Render's own `SCENE_RENDER_INTERVAL_MS = 16` (scene_render.py:135, :196) on the engine's continuous grid (node_scheduling_loop.rs:291-322, :372-377). Part 2: add `--unpaced` to stress-benchmark (staging/mod.rs:120 writes clock None today): stepped clock step_ns=16_000_000, pace None (or scaled 16x). Check the gap threshold (measurement/mod.rs:258) and host_ts windows under a stepped clock.
- Failure text: when a project fails, quote its log's error-level records first, then the tail, so the runtime's reason leads (PR 4346's run showed only uv install lines). Test: a failed project whose last lines are uv output still shows the error.
- Rerun virtual-set-1080p 3x on 990020a63 with Chrome's GPU use noted (PR 4346 run: 15.88 ms, 22 gaps under a shared GPU vs ~10.4 clean).
- Third baseline from current main: agreed. If TAT-1115 merges before part 2 uploads, regenerate the current-main baseline on top of it (a deliberate baseline-only commit in the PR) before uploading.
- §6.4/6.5 (source gate + CODEOWNERS) filed as TAT-1141, out of part 2. PR body: tolerances and verdict code still come from the PR; point to TAT-1141.
- After part 2 merges: throwaway branch on new main with only the 5 ms sleep in Scene Render (`time.sleep(0.005)` at the start of each_frame); upload its mbox to streamlib/tat-1086/proof/. Coordinator opens it as a draft PR to see red, then revert for green, then closes it.
