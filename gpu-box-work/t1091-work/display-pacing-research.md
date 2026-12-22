# Display pacing, vsync and "continuous": research for TAT-1132 / TAT-1092

Read at `origin/main` = `bcaf153c9` (PR #4345), 2026-12-16. Read-only; nothing in the repo changed.
Owner's framing: (a) node-level "continuous" = produces without an input; (b) one runtime frame
loop (the beat) per project.

## Recommendation (first)

**Yes: drop the artificial numbers from continuous frame producers.** "Continuous" should mean
"runs on the project's beat with no input"; the node owns no interval. The number moves to one
place, the project's beat, whose source is a device, a presenter, or the project clock.

1. **Supersede TAT-1132** ("settable, default 60"). Replace it with: *Scene Render, Scene,
   Instances and Model declare `execution="continuous"` with no `interval_ms` and run on the
   project beat (TAT-1092); the stress benchmark reads its gap threshold from the beat period.*
   This is one PR after TAT-1092 lands (~50 lines Python + ~40 xtask), or folded into TAT-1092.
2. **Amend TAT-1092** (it already holds the one-beat/one-coordinator design; see §6 for the
   exact text to add): beat source = `rate(n/d)` | `device(<node>)` | later `presenter(<viewer>)`
   | the existing stepped/scaled clock; the rate lives on the project's `clock` key (default
   60/1; this is the project's frame rate, like a timeline's fps, not a node's); "continuous" with
   no interval means "follow the beat"; audio/sample-block producers keep their own grid.
3. **Display vsync / VRR as a beat source is a follow-up, not TAT-1092 core.** The engine opens
   no windows since #2845 and knows no refresh rate; Studio's viewer draws latest-frame-wins on
   Chromium's `requestAnimationFrame`. Pacing from a display needs the viewer to report its
   presentation times back over the viewer control connection (a `presenter` beat source).
   Est. 1 streamlib issue (~300-500 lines) + 1 Studio issue (~150-300 lines).
4. **Default when nothing presents:** the project rate (60/1 unless the project says otherwise),
   real time. "Unlimited" is not a sensible real-time default: no backpressure exists (§4), so an
   uncapped producer would only burn GPU up to the 2-frames-in-flight budget.
5. **Max fps for the stress benchmark already exists without any setting:** a `stepped` clock
   with `pace: null` opens the next step as soon as every node finished and no node is at its
   GPU budget (`project_step_coordinator.rs:357-425`). With `step_ns` = the beat period, Scene
   Render draws every step and the step rate is the max fps. A real-time "unpaced" option
   (TAT-1086's `--unpaced`) can instead set the beat source to `rate(unlimited)` = run as soon as
   the frames-in-flight budget admits.

Sizes (streamlib): TAT-1092 as written is the bulk (generalising the barrier thread to a real
time ticker + tick index on the clock board + continuous loop following the tick + reactive
"beat follower" rule): est. 600-1000 lines incl. tests. The additions in §6 add ~150-250
(beat-source enum on `ProjectClockSpec`, `interval_ms` optional/ignored for beat followers,
benchmark reading the period). Presenter source: separate, above.

## 1. How pictures are presented today

**No display/viewer node exists in the engine.** Commit `43bb60997` (PR #2845, 2026-10-18)
"the runtime opens no windows" deleted `DisplayWindow`, the processor-owned window, the Vulkan
present target, the swapchain and HDR-metadata extensions, the window-system surface extensions,
winit and the macOS first-thread pump. `git grep -i swapchain origin/main` now finds only
comments and NVIDIA-quirk notes (`device_creation.rs:656`, `export_pool_sentinels.rs:205`,
`texture_ring.rs:155`) and the consumer RHI's extension partition test.

What presents now:
- **Studio's viewer (tatolab/tatolab-app).** The runtime holds an output port's channel open
  and the viewer subscribes to its reserved slot from its own process, reading the latest message
  (`runtime/streamlib-engine/src/core/runtime/projects_loaded_in_this_runtime/output_port_viewer/mod.rs:4-7`).
  Studio's native addon imports the frame (DMA-BUF / IOSurface) via Electron
  `sharedTexture.importSharedTexture` into a `VideoFrame`
  (`apps/tato-app/src/main/runtime_viewer_image_frame_import.ts:3-4,115-121,164`), routes it to the
  renderer (`apps/tato-app/src/renderer/view_host/port_viewer_connections.ts:69-75`, carrying
  `skipped_since_last_read`), and `viewer_view.tsx:119-131` draws it with
  `LatestPortViewerPictureDrawnEachAnimationFrame.drawOnTheNextAnimationFrame` into a `<canvas>`.
  So presentation = Chromium's compositor on `requestAnimationFrame`: vsync of the window's
  display, latest frame wins, extras dropped. VRR/G-Sync: whatever Chromium/Electron does for a
  windowed canvas (on Linux effectively fixed-rate vsync; not controllable from here).
- **PipeWire virtual camera** (`VulkanOffscreenCompositor`, kept by #2845), whose sink node
  follows its upstream's frame interval (`packages/tatolab-virtualcamera/.../__init__.py:55,658`).
- **MoQ / WebRTC gateways**, `paced_by_real_time` manual nodes.

**Present mode:** none in the engine. **Refresh rate known to graph/engine:** no; the only
refresh query (`core/display_info.rs`, `get_refresh_rate`) was deleted with #2845. No feedback
travels from the viewer to the runtime about its refresh or about frames it skipped.

## 2. Display-sync pacing that existed and was retired

| When | Commit / PR | What |
|---|---|---|
| 2025-11-05 | `0f3aba369` | "remove unnecessary clocks": deleted `core/clocks/{audio,video,genlock,ptp,software}_clock.rs` (1026 lines) incl. a vsync `video_clock` and the display sink's use of it. |
| 2025 | `8748cfa5d`, `76a57e149` | Linux Vulkan + winit display processor; review fix added the **MAILBOX fallback**. |
| 2026-05-01 | `87f0eefda` (#607) | `core::display_info::get_refresh_rate` (CGDisplayModeGetRefreshRate / winit `refresh_rate_millihertz`, 60 Hz fallback on Wayland) and a **ManualProcessor render loop "paced against display refresh rate"** (`target_fps` defaulting to display refresh) for the blending compositor; absorbed #154 "uncapped composition at camera rate despite display vsync". |
| — | `3ab6e0660` (#764), `7d22a02c2` (#1371), `5cb2d8670` (#1733), `257581a7f` (#1934), `9a9a0e8c7` (#1935), `272cf3f4d` (#1936), `943412ff5` (#2389) | Display carved into a package, present target over plugin ABI, `DisplayWindow`, the present-loop seam, processor-owned windows presented "paced by vsync" (`processor_owned_window.rs:538` at `43bb60997^`), macOS present. |
| 2026-10-18 | **`43bb60997` (#2845)** | **Retired all of it.** |

Present-mode logic just before retirement (`43bb60997^:runtime/streamlib-engine/src/vulkan/rhi/vulkan_present_target.rs:1083-1110`,
`pick_present_mode`): `vsync=true` → **FIFO**; `vsync=false` → **MAILBOX** if advertised, else
FIFO with a warning (`:1197-1204`). FIFO_RELAXED and IMMEDIATE were never used. No VRR/G-Sync
handling (no `VK_EXT_present_timing`, no adaptive-sync hints); on FIFO with a VRR monitor the
driver/compositor decides.

**Why retired:** #2845's message states the runtime opens no windows; pictures leave through
ports, the virtual camera, gateways and Studio's viewer, and CI gates prove a stream runs via
per-port written-bag counts instead of a window. The commit adds `written_bags_by_output_port`
for that. (Rationale for "no windows" beyond the commit text is not in the tree.)

## 3. Continuous nodes with a fixed interval

Engine: `ProcessExecution::Continuous { interval_ms }`; `interval_ms=0` is a **100 µs spin**
(`node_scheduling_loop.rs:362-368` `continuous_interval_ns`). Grid: `next = max(prev+interval, now)`
(`:372-378`, TAT-1045 fix `301d6ab5a`/`4ba1a3af2`, PR #4277): overrun runs again at once, no
catch-up burst. Devices (camera, microphone, speaker, MoQ, WebRTC) are `manual` +
`paced_by_real_time`, not continuous (`camera_source.py:74`, `microphone/__init__.py:43`,
`speaker/__init__.py:67`, `moq/__init__.py:233,497`).

**Artificial picture cadence (should follow the beat):**
- `scene_render.py:135,196` Scene Render 16 ms
- `scene_state.py:20` → `scene/__init__.py:405` Scene, `instances.py:134`, `model.py:165`: 16 ms
- `core_nodes/solid_color.py:33,51` 16 ms
- `tatolab-testpattern/__init__.py:211` 33 ms; `every-pin-kind/color_bars.py:74` 33 ms
- `camera-python-effects/.../neon_overlay_source.py:46,62` 33 ms
- `paint-pulse/paint_ball.py:285`, `raytracing-showcase/{rasterized,ray_traced}_scene_renderer.py:167,253` 16 ms
- `gulf-stream-neon/soundtrack_pulse.py:46` 16 ms (reads a WAV at project time; a per-frame value)

**Artificial, not a frame cadence (poll/engine plumbing; keep or rework separately):**
- `core_nodes/image_file.py:34,92` 100 ms (looks for a changed asset)
- `gulf-stream-neon/noaa_station.py:133` 16 ms (network poll; could be far slower)
- engine function nodes: `function_node_pool/mod.rs:81`, `function_node_promotion/mod.rs:31,34` 10 ms

**Sample-rate sources at a block cadence (correct rate comes from the sample rate; keep own grid,
not the video beat):** `core_nodes/oscillator.py:57`, `audio-mixer-demo/tone_source.py:41`,
`paint-pulse/synth_song.py:201`, `pulse-stage/click_track.py:46` (5 ms).

**Content timing, real (a schedule, not a rate):** `lower-third/.../lower_third_rundown.py:13,22`
(4 s per lower third), `rive-lower-third/lower_third_title_ticker.py:12` (1 s).

**Manual nodes with a settable rate (artificial but user-facing):** `browser_source.py:198-204`
and `rive_source.py:100-102`, `frame_rate` Input default 60. Candidates to follow the beat too.

Tests use many intervals (1-60 000 ms); they are fixtures, not product pacing.

## 4. "Run when downstream is ready": what exists

| Mechanism | State on main | Throttles the producer? |
|---|---|---|
| Output rings / mailboxes | `DeliveryProfile::Newest` depth 4 / `SkipToLatest`, `Ordered` depth 16 (`iceoryx2/delivery_profile.rs:50-69`); iceoryx2 `enable_safe_overflow(true)` (`iceoryx2/node/mod.rs:642`) | **No.** Lossy overwrite; refused bags are counted (`loss_counters.rs:402-420`). |
| Link borrow quota | per input port, max `MAX_INPUT_PORT_BORROW_QUOTA` (`input_port_borrow_quota.rs`) | Sizes the output pool (`node_output_surface_pool/mod.rs:15,29-61`, cap 16); no wait. |
| `StreamDelivery("newest")` | consumer drains to latest | Consumer-side drop only. |
| Reactive scheduling | runs on upstream notify (`node_scheduling_loop.rs` reactive waiter) | Pulls *from* upstream, never pushes readiness back. |
| GPU frames in flight (TAT-1080, `0bd84d41a`, PR #4319) | `GRAPHICS_FRAMES_EACH_NODE_MAY_HAVE_IN_FLIGHT = 2` (`graphics_frames_in_flight_budget.rs:35`) | **Yes, the only real throttle.** Real time: a frame past budget is **dropped** and counted (`:12-17,49-55`). Stepped: the coordinator holds the next step open while any node is at budget (`project_step_coordinator.rs:357-425`). |
| Step coordinator | one per project (`project_step_coordinator.rs:4-7`); clock board + event (`project_clock_board.rs:4-11`) | Stepped/scaled-fast only; closes a step when every node finished and nothing written is in flight. |

So "downstream ready" is not a signal in the engine. The design's "presenter backpressure" maps
onto (a) the GPU budget (already there), and (b) a presenter-reported cadence (missing). A
consumer pulling at its own pace is what newest-wins already gives, without slowing the producer.

**What it would take** to make a renderer run "when downstream can take a frame": a
per-output "ready" count from readers back to the writer (iceoryx2 request/response or a
consumed-count on the existing loss-count board), and a scheduling mode that waits on it. That is
a second pacing system beside the beat, so it contradicts "one system per concern". The beat +
frames-in-flight covers the game-engine shape: the loop ticks at the presenter/clock rate, the
GPU budget absorbs a slow frame, missed ticks are skipped.

**No consumer (stress benchmark):** with a fixed interval it runs at that rate; with
`interval_ms=0` it spins at 10 kHz and the GPU budget drops frames. On a beat it runs at the beat.
In stepped-unpaced it runs as fast as nodes + GPU budget allow: that is the max-fps measurement.
**Several consumers:** each link has its own mailbox; producer rate is unchanged; each reader
gets newest. A single presenter can drive the beat; others sample.

## 5. TAT-1082 (two frames in flight) inside the beat

TAT-1082 (Todo) pipelines Scene Render on the budget TAT-1080 landed. Inside the beat:
- On tick N, the node calls its frame; admission asks the budget. **A frame still in flight
  counts against tick N only when two are already outstanding** (budget = 2). With one in flight
  the CPU builds tick N while the GPU draws N-1; frame period ≈ max(CPU, GPU).
- If both slots are busy at tick N (real time): the frame is dropped and counted
  (`DroppedAtTheFramesInFlightBudget`), i.e. **a missed tick is skipped and counted, no
  catch-up**, matching TAT-1092's Done-means and `next_continuous_deadline_ns`'s `.max(now)`.
- Stepped/scaled-fast: no drop; the step does not open until no node is at budget, so
  deterministic hashes (TAT-1075) hold.
- With a presenter beat at 144 Hz and a 10.6 ms GPU frame: ticks every 6.9 ms, ~every third tick
  finds both slots busy → ~94 fps delivered, evenly skipped; on VRR the presenter would follow.

## 6. Does TAT-1092 capture (a) and (b)?

**(b) one beat per project: mostly yes.** It has: one coordinator per project extended to real
time, exact rational rate or camera arrival, tick index on the clock board, reactive beat
followers, missed-tick skip, pluggable source (Dec 12 note), ticks counted from an agreed start,
timeline time separate.

**Missing / to add to TAT-1092:**
1. *Where the rate lives and its default:* the project `clock` key (`ProjectClockSpec`,
   `streamlib-runtime-client-contract/.../project_clock_spec.rs:20-50`) gains a `beat` with source
   `rate {num, den}` (default 60/1) | `device {node}`; `DEFAULT_SCALED_PROJECT_CLOCK_STEP_NS`
   (`:10`, already "one frame at 60 Hz") becomes derived from it.
2. *(a) explicitly:* "A continuous node that declares no `interval_ms` runs once per beat tick;
   Scene Render, Scene, Instances, Model, Solid Color, Test Pattern drop their intervals. A
   continuous node with `interval_ms` keeps its own grid (sample-block audio sources, polls,
   schedules)." Today `interval_ms` absent = 0 = 100 µs spin (`node_schema.rs:221`,
   `node_scheduling_loop.rs:362-368`), which must change meaning.
3. *Presenter as a future source:* list `presenter {viewer}` beside timecode/PTP in the Dec 12
   note, stating the engine has no display since #2845 and the viewer would report presentation
   times.
4. *Audio stays out:* sample-rate producers and the speaker/microphone are not beat followers.
5. *Benchmark:* the gap threshold reads the beat period (`xtask/src/stress_benchmark/measurement/mod.rs:258`,
   `render_score/moving_clip` `SCENE_RENDER_INTERVAL_MS`); max fps = stepped clock with
   `pace: null`, or a real-time `rate: unlimited` for `--unpaced` (TAT-1086).
6. *Done-means:* Scene Render at 120 Hz beat draws ~120 fps when its frame fits (absorbs
   TAT-1132's test).

**Exists vs missing, with sizes:**
- Exists: step coordinator (852 lines), clock board + wake event (662), continuous loop with
  stepped mode and no-catch-up grid (903), GPU frames-in-flight budget (329),
  `paced_by_real_time` device nodes, newest-wins delivery, viewer latest-frame-wins on rAF.
- Missing: real-time tick in the coordinator (~200-300), tick index on the board (~50-100),
  continuous loop follows the tick instead of its grid (~100-150), reactive beat-follower rule
  (~100-200), camera-arrival source (~100-150), beat spec on the project clock + schema
  (~80-120), node interval removal + benchmark period (~90). Presenter source (separate,
  ~450-800 across two repos).
