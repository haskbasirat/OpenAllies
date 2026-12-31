# Independent review of Builder definitions

All 252 synthetic cases and six cases using game data matched across the
original and v14 releases at three precision settings. Five focused tests
passed. Of 1,084 definitions, five contained builder information with 15
references.

The review caught an omission. Random actors can be builders or appear among
their choices. The corrected checks cover both roles, duplicate entries,
list order and which earlier changes survive a failed lookup.

The review covered builder choices in isolation. It did not verify all game
data loading, unusual allocation failures, exact error messages or a playable
battle.
