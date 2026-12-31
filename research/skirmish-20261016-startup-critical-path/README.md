# Battle startup review, October 16, 2026

**Development 09.** None of the 80 maps in this survey completed immediate
object initialization or reached a playable battle. Twenty passed the checks
for reading saved records and a later loading step. Those twenty still
needed the remaining startup steps.

## Where loading stopped

The review grouped 796 records by the first missing result each encountered.

| First missing result | Records |
| --- | ---: |
| Combat value for the unit or building | 577 |
| Change to the unit's state | 151 |
| Assignment of a formation leader | 68 |

These are counts of affected records. Many hit the same problem, and earlier
stops could hide later failures. The review identified 11 areas involved in
initializing objects, including placement, terrain height, visibility and
detection memory. Resolving any one of them would leave other work open.

The review also distinguished TimeGate’s gameplay boundaries for settlements
from the Gamebryo models used to draw them. Visual size alone could not
establish a settlement’s gameplay boundaries.

## What a playable result would require

1. Load a complete original map, place its objects and start the mission.
2. Confirm that actual simulation updates keep time, orders and random
   events consistent with the original game.
3. Finish a human-versus-AI match with unit orders, combat, construction,
   resources, fog of war, victory or defeat, saving, reloading and restarting.
4. Check multiplayer hosting, joining, commands and save transfers on
   separate PCs and connections. Separate internet connections were
   unavailable for this review.
5. Verify campaign objectives, transitions, World War II progression and
   compatibility with original saves.

This was a review of existing Development 09 results. It added no new test
runs and changed no SDK, game files or releases. The counts cannot establish
a completion percentage or release date.
