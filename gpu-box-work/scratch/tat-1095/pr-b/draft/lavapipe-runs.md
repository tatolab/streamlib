Both runs go in the Tests section and in gate-results.txt:
- First full lavapipe run on c9ff60ece (tat-1095-b-c9ff60ece-lvp.log, 05:30 EST): 3634 run, 3633 passed, 1 failed, 261 skipped. Failed: `a_lease_taken_while_the_unleased_service_stops_starts_it_once_it_has_stopped`.
- Cause: an existing race that this change does not touch: `stop_the_service_and_remove_its_socket` clears `previous_supervisor_is_stopping` before the old supervisor, which holds the lock file, is dropped. It gets its own issue.
- Whole suite rerun on the same commit (tat-1095-b-c9ff60ece-lvp-rerun1.log): @@RERUN
