- `RhiCommandRecorder::record_an_offscreen_draw` is the deliberate replacement for `offscreen_render`. It draws through its kernel's first descriptor-ring slot, so a kernel the recording already recorded is refused.
- Order: a list that ONLY READS what another writes runs after the writer. Two writers of one subresource always keep the order given; one that reads and writes counts as a writer (a filter in place given ahead of its producer runs over the tick before's picture: TAT-1182). In a ring, the list given first drops only the reads closing the ring and sees what was there before, as on main.
- A list left until the rest are submitted (its kernel's slots all taken) adds no edge, so its reader can run before it. Same on main; TAT-1182.
- One SubmitInfo2: an early node's reader waits for the whole compile; cost in ms from the two-scenes benchmark, if it shows.
- The points 1 and 2 results per commit.
- Queue family is NOT tracked in the state, though the issue asks for it: every pass runs on one queue, so the field would hold one value nothing reads. Say it isn't met and why, and that the line has moved to TAT-1097.
- MoltenVK gains are not measured; TAT-1097 covers that. Part C is measured on the 3090 only.
- The compile cache serves retained programs only; one-shot lists and dispatch_compute_kernel_batch compile each time.
- The merged submission waits on nothing per node, but a node's own tick still waits for its list in some cases (in the body name the kinds, with no fixed count):
  1. It binds a tensor that something outside the engine may write while the list runs, such as one a helper holds a writable view of.
  2. It copies out of a pixel buffer whose memory was handed out as a raw handle, so it too may be written meanwhile.
  3. It is a tick of a retained program and copies out of any pixel buffer. The tick's answer cannot name the buffer, so its helper would not know to wait before writing it again.
  4. It is a tick of a retained program and may write a tensor that carries a completion. The answer cannot name the value that completion reaches, so a reader would not know what to wait for.
  Besides these, a list also waits where it writes something whose readers cannot be told when it is done: a texture another process may import with no completion timeline, a texture handed out as a raw handle, a pixel buffer a copy fills, or a storage buffer with no completion timeline that a dispatch writes (or that a draw may write, where another process may import it).
- Whole lists are ordered across nodes; passes of two nodes are never interleaved.
- Culling and shared rendering scopes work within one list.
- New test: two dispatches with no barrier between are reported as SYNC-HAZARD-READ-AFTER-WRITE, so the sync validation runs do look at shader accesses.
- Runs on the coordinator's machine, lavapipe: 1617d84e9 passed 1,023 graph, submission, compositor and drawing tests, clippy clean; d900b8689 compiles without a warning, 9 ordering tests pass, the exhaustive one in 0.30 s (debug). Full engine library on d900b8689 there (lavapipe, layer 1.3.275, Ubuntu 24.04): 3,836 passed, 75 skipped, none failed; clippy with -D warnings, fmt, spelling and all 8 source gates pass. Whether synchronization validation was on is not known, so don't claim it. None of it covers the heuristic test, 7c7c9f709.
- Part B is PR 4394. Main is at c8bde1dd (PR 4393, no shared files). The coordinator rebases part C; don't rebase here.
- To run on C's GPU turn, on the 3090 and lavapipe: `ci-the-validation-layer-reports-an-error` with STREAMLIB_VULKAN_SYNC_VALIDATION=1 and no abort, expecting 3 passes and no skip; then `c-heuristicoff`, where only the new test may fail. Layer 1.4.341 here, as on hosted CI; the coordinator's machine has 1.3.275.
- Results are for part C on c9ff60ece, the tree before the rebase onto c8bde1dd, which shares no files with it. Say so, as part B's body does.
- OPEN after the handover: binding resolution takes about 0.1 ms longer since part B, cause not measured (candidate: `the_accesses_of` in accesses_of_a_lowered_pass.rs). The planning timers still have to be fitted to part C.
