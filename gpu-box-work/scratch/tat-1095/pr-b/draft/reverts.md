Each behavior was undone on its own, and the file restored afterwards. **@NRED@ reverts fail a test**, 40 on the 3090 and 1 on lavapipe on the coordinator's machine. Reverts that stayed green: @GREEN@.

- **One was caught by the validation layer**, as a write-after-write hazard: submitting several lists together without recording again a list whose starting states have changed.
- **All the others were caught only by assertions** on the compiled graph, the refusal, the pixels or the counters. The layer reported nothing for them.
- **Two more did not compile and are not counted.** One was corrected and run as `storedeclared2`, the one on lavapipe. The other compared pass names, which only test builds have, so there was no behavior to break.

Each one, with the tests it fails, is in [gate-results.txt](https://gh-artifact.tatolab.com/streamlib/tat-1095/pr-b/gate-results.txt).
