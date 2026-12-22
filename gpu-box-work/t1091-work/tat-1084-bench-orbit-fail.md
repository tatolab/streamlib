# Why PR 4346's stress benchmark reported the two 50-material scenes failed

PR 4346 is TAT-1084. The run is 49909793609, job 153826123861, at merge commit 990020a63. Its comment is 7786839612.

## 1. The cause

Each of the two new stress comps has the same asset id as the project the benchmark stages it in. The project's root comp then places a comp whose id is its own, and the runtime refuses that as a cycle.

I reproduced it locally on the TAT-1084 branch (7e8e354b4), with the comps as they are in 990020a63:

```
cargo xtask stress-benchmark virtual-set-50-materials-camera-orbiting --first-frames-within-seconds 120 --out ~/worktrees/scratch/tat-1084/bench-orbit-fail/repro
```

The project's own log (`project/.tatolab/logs/project.jsonl`, the one record at level `error`) says:

```
the project `stress-virtual-set-50-materials-camera-orbiting-project-c8d61a` failed: its graph document
`project.comp.json` holds a comp fragment that does not load: the comps comp a6f2f292-db8d-5663-b7d3-8e8c611e35b4
-> `main` (a6f2f292-db8d-5663-b7d3-8e8c611e35b4) hold one another as fragments in a cycle, so none of them loads
```

The staged `tatolab-project.json` has `"project": "a6f2f292-db8d-5663-b7d3-8e8c611e35b4"`, which is the comp's own asset id. Here is why the ids collide:

- `xtask/src/stress_benchmark/staging/mod.rs:110` stages each project as `project_uuid_of(stress_project)`.
- `project_uuid_of` (`:209-211`) is `Uuid::new_v5(&STRESS_PROJECT_NAMESPACE, name)`.
- The TAT-1084 review round (commit 1c61c2ad5) derived the two comps' asset ids with the same namespace and the same name. That gives a6f2f292… for camera-orbiting and dd18a937… for cubes-moving, so each comp's id equals its project's id.
- The check before that round used a random `uuid4` asset id, which is why it ran (188 frames) and the collision went unseen.
- Every other stress comp's id differs from its project id. For example, virtual-set-1080p's comp is 53f8f103…

The CI run failed the same way, 2 s after the venv sync, for both scenes. The runner's `_temp` copy had already been removed, so I couldn't read its log there.

## 2. What it affects

- **The report-only stress job only.** The two scenes can't load, so the job has no numbers for them.
- **Not PR 4346's behavior.** Scene Render, the engine and the wheel are unaffected. The 50-material runtime test builds its own project and passed.
- **The job's reason text was the wrong end of the log.** The xtask quotes the last lines of the project log. Those were uv's install lines, logged after the load had already failed, so the real error never reached the job summary or the comment.

## 3. Fix, and where it goes

- **TAT-1084 fix1 (it's TAT-1084's defect).**
  - Give the two comps ids of their own that can't equal any staged project id, for example a fixed random UUID.
  - Add an xtask test: every committed stress comp's asset id differs from `project_uuid_of` of its name. Show it red on the current comps.
  - Then rerun both scenes through `cargo xtask stress-benchmark`.
- **TAT-1086 part 2 (the benchmark's failure text).**
  - When a project fails, quote its log's `error`-level records first, and only then the tail, so the runtime's own reason leads.
  - Add a test: a failed project whose last lines are uv install output still shows the error.

## Also: virtual-set-1080p in that run

The same run measured virtual-set-1080p at 15.88 ms whole frame with 22 gaps, against about 10.4 ms in the clean runs earlier today (three runs each of 3f94ff989, f2f6bae87 and 4d1585e21 gave 10.33–10.45 ms). Chrome's gpu-process shared the GPU during that run, as its comment notes. A rerun of 990020a63 three times, with Chrome's GPU use recorded, is queued for when the GPU is free. Until then, load is the likely cause, not yet confirmed.
