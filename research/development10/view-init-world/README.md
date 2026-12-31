# Development 10 · Preparing terrain and scenario effects

The team checked terrain setup against the loaded map’s size and heights. It also checked which scenario actions requested a visual effect, including repeated requests for the same effect.

| Check | Paired cases | Runs across the original game and v14 |
| --- | ---: | ---: |
| Terrain settings and scene setup | 48 | 96 |
| Scenario effects and request order | 45 | 90 |

All three setup tests and both effect tests passed. The comparisons included three precision settings, changes in the amount of terrain data and a missing effect partway through a request list.

Some effects still needed their actual resources. This checkpoint ended before the terrain, camera, effects and graphics device all worked together in a running battle.
