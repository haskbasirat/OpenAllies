# Computer player setup

This checkpoint follows [routing preparation](../phase7-readiness/). It covers how a new computer player learns about kingdoms and regions and receives its initial goals.

## Findings

Registering a kingdom preserves earlier region records. Explored tiles, currently visible tiles and supply coverage depend on live conditions. Saved terrain by itself cannot establish what a player knows.

Each region receives three initial goals. The player’s profile determines the neighborhood it considers and which recruiting options it can use. Missing options are skipped, and a zero or negative ability count creates no ability goals. A controller can exist before its player is ready.

## Checks and limits

Five Rust tests compared the resulting state and order of events with reference cases.

| Area | Recorded coverage |
| --- | --- |
| Kingdom and region setup | 21 sequences with 168 registrations |
| Unit classification and sightings | 88 classifications, 48 lookups and 16 sighting table creations |
| Controllers and unit activity | 6 setup and notification sequences and 192 activity checks |
| New computer players | 18 complete startup cases |

The startup cases covered zero, one or many recruitment options, obsolete kingdom goals, missing entries, different search depths and maps with overlapping, disconnected or disabled regions.

Live profiles, kingdom data, visibility, special-unit registration and updates to the army and region totals still needed integration. The checks did not cover later decisions, resetting an existing player, restoring older saves, a complete match or multiplayer. No original executable, save, asset or release file was replaced.
