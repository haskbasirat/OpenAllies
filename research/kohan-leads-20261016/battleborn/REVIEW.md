# Battleborn reference review — 2026-10-16

**Battleborn is a gameplay mod for Kohan II.** Ensrick's documentation says
players need the retail game data and a separate Modern Rebuild executable.
The reviewed material supplied neither that executable nor the original
Kohan II or Gamebryo engine.

## What the comparison showed

| Topic | Finding for Axis & Allies (2004) |
| --- | --- |
| Animation names | Both games have checks for missing ability and idle animation names. The Axis & Allies records also mention unequal animation durations. This review did not run a new loading test. |
| Game data | The mod's changelog describes a setting accidentally assigned to the preceding upgrade. That is a useful example of how valid text can affect the wrong object. |
| Loading order | The mod author describes uncertainty about the order in which names are resolved. The reports about startup and multiplayer checks apply only to that project. |
| Game archives | Both games use the RWD archive family. Details specific to Kohan II do not establish compatibility with Axis & Allies. |

The mod deliberately changes costs, garrisons, production, health, unit limits
and the economy. Those values cannot establish the original Axis & Allies rules.
The selected files did not resolve combat values, model animation, materials
or battle startup. The author's report of reaching the main menu was not
independently reproduced.

## Reference and rights

[Ensrick/kohan2-battleborn at the reviewed commit](https://github.com/Ensrick/kohan2-battleborn/tree/7f911fa8da5d53c1b7d0264f1a03d0cfab88f250) identifies version `0.2.4-dev`,
commit `7f911fa8da5d53c1b7d0264f1a03d0cfab88f250`, dated
`2026-10-12T00:07:05Z`. The corresponding tree is
`f486540655236cb190d3ddaf4c809db92ee2cca1`.

The review covered 13 selected text files (127,809 bytes) from a tree of
170 files. They included the README, license, contribution notes, checklist,
changelog, mod information and seven tools. The downloaded text matched the
published files. No game assets or executables were downloaded, and nothing
from the project was run, installed or included in OpenAllies.

The [LICENSE](https://github.com/Ensrick/kohan2-battleborn/blob/7f911fa8da5d53c1b7d0264f1a03d0cfab88f250/LICENSE) grants MIT terms for Ensrick's original work and explicitly
excludes TimeGate game content. GitHub reported `NOASSERTION`. The notice
itself is the basis for this distinction. No permission to redistribute
TimeGate or Gamebryo software or assets was established. The original
notices were preserved.
