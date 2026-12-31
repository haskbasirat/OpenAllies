# Battle terrain and ground height

The terrain test loaded all 80 original maps at three precision settings for
240 loads. It checked both height layers, land and water classifications,
passability and 1,968 ground samples between grid points. The source set held
144 terrain types, 410 variations and eight biomes at every setting.

## Why four maps differed

The original game follows a terrain alias once. The earlier viewer followed
chains of aliases. If only the final name in a chain exists, the game keeps
the preceding terrain variation or, for the first cell, the biome default.
This affected four maps.

| Map | Cells using fallback in the viewer | Cells using fallback in the game | Terrain flags changed |
| --- | ---: | ---: | --- |
| DeveloperMaps/(4FFA)TropicalCruise.RMP | 25,938 | 26,256 | Yes |
| DeveloperMaps/cutscene_short_02.rmp | 34,881 | 35,127 | Yes |
| TrailerMaps/allies02_guadalcanal.RMP | 17,551 | 17,633 | No |
| TrailerMaps/axis12_hawaii.RMP | 45,451 | 45,950 | Yes |

The other 76 maps agreed with the earlier comparison. All 80 map files and
160 height layers matched the original data. Separate checks covered 3,702
lookups, 912 terrain property cases and 3,936 ground samples across the original
and v14 releases.

## Limits

None of these maps overrides the terrain resolution. Maps with such overrides
remain unsupported. The tests covered the ground surface before play. They
did not test terrain changes during play, pathfinding, a full battle, saved
games or multiplayer.
