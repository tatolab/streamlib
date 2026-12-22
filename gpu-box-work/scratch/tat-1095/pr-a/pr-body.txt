<!-- claude-projects-attribution: {"github_login":"tato123"} -->
_Requested by **Jonathan** · [project thread](https://claude.ai/code/project/chan_015fwti3Hi7QxFstBM5EuxUC?thread=cmsg_015fwti3Hi7QxFstBM5EuxUCQT1RVQ3BASi4QjTEUgWbf2)_

## What changed and why

Part of TAT-1095. Covers TAT-1116 and TAT-1186.

Until now each pass list worked out its barriers while it recorded, and most of them waited on every earlier command and made every kind of access visible. This PR makes a pass list compile a render graph first and record exactly the barriers that graph planned.

- **The compile is pure** (`render_graph_compile/`). It takes the passes, what each reads and writes, and the state each resource enters in. It answers the barriers before each pass, one closing barrier, how each target starts, and the state each resource is left in. It makes no Vulkan call, so it is tested as data.
- **One barrier call per pass boundary** (`barrier_batch.rs`). Every barrier names the stages and accesses the passes declared, over only the levels and layers they touch. That is TAT-1116.
- **An exact closing barrier.** It waits only on what wrote or read the resource, and makes it visible only where a later reader of its resting layout reads. That is TAT-1186.
- **A registration holds what its texture was last left with**, not its layout alone (`TextureAccessLeft`). Every writer outside a pass list now says what it leaves: uploads, staging copies, color conversions, traces, imports, textures acquired back, and the texture ring.
- **A list prepared ahead is checked again at the submit** by compiling from the states it finds then. It is recorded again only if the barriers would differ.

The declared pass order is unchanged. Merging, culling and the compile cache are the next PR.

### Found and fixed while building this

- **Copying from a surface nothing wrote.** An early version of this branch let such a copy run if a pass had sampled the surface first. Sampling moves the layout, and the check read "never written" from the layout. The compile now tracks what was written separately from the layout. It was not intermittent: with the fix disabled the test fails 20 of 20 times. On this commit it passes 20 of 20 alone, and the 447 related tests pass in 5 of 5 runs. The test itself was not changed, and `main` never had the bug.
- **Clearing part of a texture.** A cleared target that covers one slice of a volume, or part of a level, now keeps the rest of the texture.
- **Buffers written outside a list.** A list now waits for a dispatch, copy or trace that wrote a storage or pixel buffer it reads.

## Tests

All on commit `436d1d0c0`, with synchronization validation on and the first validation error stopping the test:

| Run | Result |
|---|---|
| Full engine library, lavapipe | 3593 passed, 0 failed, 261 skipped |
| Full engine library with hardware tests, RTX 3090 | 3849 passed, 0 failed, 5 skipped |
| Stepped picture hashes, both GPUs | unchanged |

- The 5 skipped on the 3090 are 3 measurement tests marked ignored and 2 the profile leaves out because they raise a validation error on purpose. Lavapipe also skips the 256 tests that need the hardware feature.
- The compile has golden barrier lists, plus random graphs judged by an independent checker written from the Vulkan rules.
- Each writer that changed has a test that reads its output through a pass list. Where the writer does not wait for itself, the GPU is held back until the list is submitted, so the two really overlap.

One existing test can fail under load, on `main` too: `members_on_the_beat_are_compiled_at_the_clocks_compile_point`. It needs two threads' ticks to arrive within half a frame period on a real clock. It failed once in a full run on an earlier commit of this branch. Run with all the graphics and frame program tests, it then failed 0 of 20 times on this commit and 2 of 40 times on `main`, with the same counts each time. It is filed as TAT-1187 and not changed here.

### Revert proof

Each change was undone on its own, on the 3090, and the file restored afterwards. Every result is in `gate-results.txt`. There are two kinds of proof, and they are not equal.

**The validation layer reported a hazard (`SYNC-HAZARD`) on the intended resource:**
- a trace's stage, the state it notes, and the state it waits on
- the closing barrier of a list
- the state left by a list ahead of this one, and recording again when it differs
- a storage buffer and a pixel buffer written by a dispatch, and a buffer written by a trace
- the closing barriers of a pixel buffer upload, an acquire back, and the two color conversions into a texture

**Caught only by comparing state, layout or pixels, with no hazard shown:**
- wrong layout reported by the layer: the notes left by a pixel buffer copy, both conversion destinations, a conversion source, an acquire back, and the image frame stage
- by assertion: import, texture ring, both uploads that wait for themselves, staging copies, memory written outside every queue, the partial clear, and the refusal of a resource named as the wrong kind

**Not proven by any test:**
- **The wait before the CPU reads a converted pixel buffer.** Dropping the host stage and access together fails no test, and neither does going back to `main`'s host-only barrier. The `host` line in `gate-results.txt` is red only because that revert leaves an invalid barrier, so it proves nothing about the wait.
- **The stage a color conversion notes for reading its source.** No test fails if it names the wrong stage, because the conversion's barrier on its destination already orders its reads before later work. Only the layout it notes is proven.
- **The macOS paths**, below.

## Speed

**No speed gain is claimed.** A helper's wait for its tick answer, RTX 3090, branch and `main` alternating in one session on a quiet box, 10 rounds each. Figures are the mean of the rounds' medians, with the range, in µs:

| Build | Case | `main` | This PR |
|---|---|---|---|
| Debug | off the beat | 679 (640-725) | **768 (731-833), slower** |
| Debug | on the beat | 779 (643-854) | 786 (697-916) |
| Optimized | off the beat | 273 (213-389) | 240 (212-266) |
| Optimized | on the beat | 279 (190-428) | 308 (213-448) |

- **In a debug build, ticks off the beat are about 75-90 µs slower.** The ranges do not overlap. Temporary timers, not in this PR, showed why: planning a list's barriers takes about 40 µs there, and off the beat that happens while the shared submit lock is held, so members ticking together also wait for each other's planning.
- **In an optimized build no slowdown shows in the answer.** The ranges overlap in both cases, so neither difference counts as a gain or a loss.
- **The submit lock is still held about 4.5 µs longer in an optimized build** (41.9 against 37.4 µs). The whole submit step was 79.8 µs (59.8-97.5) against 63.1 µs (50.0-72.2) in the same timed runs; those ranges overlap, but point the same way.
- The next PR's compile cache is expected to remove most of that. That is not measured yet.

Every round is in `speed-results.txt`.

## Gates

`cargo fmt --check`, both workspace clippy runs, `cargo xtask check-all-source-gates`, `scripts/run-structure-lints.sh` and the word check all pass on `436d1d0c0`.

## Notes for the owner

- **macOS is not exercised by CI.** Two changes there have only been read, not run: a list now reads an IOSurface-backed texture that Vulkan never wrote as being in `GENERAL`, and the conversion from an adopted NV12 IOSurface now notes what it leaves. Both belong on TAT-1172's Mac pass.
- **Nothing changed in the SDK or the wire format.** The registration functions are engine-only. The one caller outside the engine is the smoke test node.
- **Buffers have no per-buffer history.** Each kind of buffer enters a list in a fixed state that covers the writers it can have, so a list may wait on a buffer nothing wrote recently.
- **A kept target that was only sampled before is now cleared as never written**, within one list. Across lists it still counts as written, as on `main`.
- **A trace and its barrier are still two submissions**, as before.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
