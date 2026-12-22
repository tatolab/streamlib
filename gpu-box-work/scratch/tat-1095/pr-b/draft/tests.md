On commit `c9ff60ece`, with synchronization validation on and the first validation error stopping the test. The validation layer is 1.4.341, except in the second lavapipe run, which ran on the coordinator's machine with layer 1.3.275 and this commit's patch applied there:

| Run | Result |
|---|---|
| Full engine library with hardware tests, RTX 3090 | 3890 passed, 0 failed, 5 skipped |
| Full engine library, lavapipe, first run | 3633 passed, **1 failed**, 261 skipped |
| Full engine library, lavapipe, second run, on the coordinator's machine | 3808 passed, **10 failed**, 75 skipped |
| Stepped picture hashes, both GPUs | unchanged |

- **The first run's one failure is an existing race that this change does not touch:** `a_lease_taken_while_the_unleased_service_stops_starts_it_once_it_has_stopped`. Stopping the service says it is done before the old supervisor lets go of the lock file. That is TAT-1189, fixed separately. It did not fail in the second run.
- **Nine of the second run's failures are hazards reported in `device_export_and_write_back_tests`**, five read-after-write and four write-after-write. All nine give the same kind of hazard on `main` (232c30aae) in the same setup, and this change does not touch that code. All 15 tests of that file pass with layer 1.4.341, on lavapipe and on the 3090. The host waits for the first copy between the two submissions. That the older layer cannot see this wait is the likely cause, but it is not confirmed.
- **The tenth is a message from the validation layer about itself:** "timeout waiting for timeline semaphore state, most likely a validation bug". That test passes 3 times out of 3 on its own.
- **Both 50-material stress scenes draw the same pictures as before this PR.** They were drawn on a stepped clock at 1080p on the 3090, twice on each commit, and every hash matches: all 241 time codes of the orbiting camera, and all 25 pictures of the moving cubes. The cubes were held at fixed poses instead of swinging.
- **That comparison ran without anti-aliasing**, because its history makes every picture new. The ordinary stepped picture test has anti-aliasing on, but its scene has no MaterialX materials. So no test compares merged draws and anti-aliasing together.
- The compile is tested as data: golden lists, plus random graphs judged by an independent checker written from the Vulkan rules, which now also tracks what each target holds.
- **A producer and its consumer in one compile behave as on `main`.** The same tests ran on this commit and on `main` (232c30aae), on lavapipe on the coordinator's machine. Every printed line is identical, and neither shows a synchronization hazard. On the 3090: @WHICH@.
  - A linked consumer sees the producer's new picture.
  - In a loop, the reader sees this compile's picture when the producer comes first in node order, and the one before otherwise.
  - Two nodes in a chain behind a loop have the same depth.
  - **One test fails on both, the same way:** a consumer copying a surface its producer first writes in the same compile is refused (`RunRefused`). `main` already does this, and it goes to TAT-1182.
