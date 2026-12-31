# Firefight local startup checks

The startup test followed the selected Firefight map from local hosting through background loading. **No attempt in this report started a playable battle.** The main launch could succeed while the worker still failed. Accepting the load required a completed mission matching the selected map and mode, followed by separate steps to activate the game.

## Results by attempt

| Attempt | Last confirmed result | Remaining problem |
| --- | --- | --- |
| 01 | Reached synchronization logging | The required thread check was missing. |
| 02 | Passed the thread check | Map text was unavailable during the header lookup. |
| 03 | Local hosting and launch succeeded | Loading stopped at a duplicate team name when the map text was added twice. |
| 04 | Both teams and all seven kingdoms completed initial setup | The game could not remove an unused kingdom. |
| 05–06 | No runtime result | Both builds failed to compile. |
| 07 | Launch and the same nine setup checks passed | Removing the unused kingdom still failed after 98.53 s. |
| 08 | No runtime result | The build failed to compile. |
| 09 | Launch succeeded using current interface text | The supply setting override was unresolved. Loading stopped after 5.48 s, before world setup. |
| 10 | Supply settings, unused kingdom removal and objectives passed | A start location still referred to a removed kingdom. Loading stopped after 55.84 s. |
| 11 | Five unused start locations were skipped and 10 initial setup steps completed | Actor creation required missing placeholder data. Loading stopped after 75.39 s. |
| 12 | Ten unused start locations were skipped and 566 setup steps completed | The first city encountered at step 567 required zone handling. Loading stopped after 93.36 s. |
| 13 | The city reached zone movement | Tile information was unavailable. The city remained incomplete, leaving 566 completed steps after 76.67 s. |

## Evidence and limits

Attempts 05, 06 and 08 have no runtime reports. The seventh attempt retained additional diagnostic snapshots. Later changes do not alter these results. Attempt 14 was planned to check the tile information, with no result recorded here.

Separate checks covered 60 missing-owner cases, two focused tests and 15 library tests. The city check covered 78 cases. The application notification check covered 24 cases. These results apply only to those individual checks.

The runs used a custom build and separate application, simulation and loading threads. Some errors returned enough information to inspect the partially loaded world. Others did not. Full application startup, repeated simulation and network updates, recording and battle activation still needed testing. The additional checks for text handling and loading without a preliminary data read were pending.
