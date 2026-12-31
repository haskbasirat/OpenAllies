# Independent review of saved formation leaders

The reviewer repeated all 678 cases across the original and v14 releases
at three precision settings. Four tests passed, including checks of
formations and directions. The author's test cases were unchanged.

Changing a formation leader affected the former leader's position before
the new leader's position was calculated. Assigning the same leader still
triggered both calculations. If positioning failed partway through, earlier
changes and random draws remained in effect.

The review also checked missing members, mismatched owners and duplicate
formation identifiers. A unit with saved behavior data could still reach an
unsupported step. Exact diagnostic text across languages and unusual numeric
values was outside the comparison.

These checks did not establish that all units finished loading, a battle
could start or multiplayer worked. No vendor SDK implementation was used.
The reviewer left original assets, game files, saves, profiles and releases
unchanged.
