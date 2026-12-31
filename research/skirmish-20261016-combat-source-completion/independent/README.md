# Independent review of combat values

Three runtime tests and four calculation tests passed. Each of six comparisons
across the original and v14 releases covered 1,028 sets of three values and
5,333 events in order. The review also verified 1,647 source identities,
54 reference files and the complete set of recorded Windows results.

## A mismatch the review caught

A result from one set of game data could be accepted with a different set.
The corrected checks reject a changed source file or a change to the setting
that controls which values are discarded. They also check all ten numeric
settings before accepting results.

The six comparisons predate this correction. Their inputs and calculations
did not change. The final runtime tests covered the correction, and all
13 files in the final review matched their recorded checksums.

## Limits

The comparison uses a recorded Windows reference. It does not establish the
settings of a running game. Missing prerequisites prevent completion. If a
calculation fails midway, some earlier results may remain and the operation
cannot be retried in place.

The review covers this calculation only. Loading the whole game, restoring
unit placement, skirmishes, networking and campaigns remain outside its scope.
The independent reviewer preserved the author's original test data. Further
results are in `findings.json`.
