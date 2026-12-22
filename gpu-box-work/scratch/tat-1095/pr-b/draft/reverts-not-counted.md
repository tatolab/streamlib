For gate-results.txt, not counted as red:
- `storedeclared`: did not compile, so it tested nothing. Corrected as `storedeclared2` (revertsb2.py): @@STOREDECLARED2
- `keptname`: did not compile, and is dropped. It made the kept compile's match compare pass names. A pass has a name only in test builds (`#[cfg(test)]`), so production code has no name to compare and there is no behavior for a revert to break.
So the full count is 41 reverts: 40 of the first 42, and `storedeclared2`.
