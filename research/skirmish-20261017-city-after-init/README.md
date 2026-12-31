# Loading a city and its area of influence

17 October 2026

The Firefight map loaded 566 objects before it reached a city. Attempt 12 stopped while setting up the city's area of influence. By attempt 19b that step succeeded, but the game still could not add the city to its kingdom. The city was the 567th object and remained incomplete.

## What the tests covered

| Check | Cases | What it established |
| --- | ---: | --- |
| City area | 78 | The area moves to the city's position only if creation succeeds. Missing radius data stops setup. |
| Mission state | 120 | The game checks whether the mission has begun before applying area effects. |
| Terrain and objects | 1,008 | Buildings and other objects block movement according to their type, size and tile. |
| Diplomacy | 3,456 | In 96 sets of relationships, the game distinguished friendly, hostile and unowned objects. |
| City interactions | 96 | Invalid targets, dead units and the city's own building were rejected. |
| Occupied tiles | 102 | An empty tile or an outdated reference did not count as a live blocker. |

The focused checks passed. A correction to the coverage report left the 120 mission-state results unchanged. The first build check was blocked by unrelated compilation errors and a later check passed.

## Firefight results

- Attempts 13 and 14 stopped at terrain data and mission state, respectively.
- Attempts 15 and 16 stopped at object classification and ownership relationships.
- Attempts 17 and 18 reached city interactions and the check for a blocked tile.
- Attempt 19 failed to build. The corrected build, 19b, initialized the city and stopped during ownership registration.

No run here showed a valid unit completing a city interaction, a finished map load or a playable mission. Attempt 20 was still pending.
