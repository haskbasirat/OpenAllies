# Phase 8 definition loading

## Catalog checks on 2026-10-14

The definitions team checked the v14 catalog in game index order. Two local-data tests still expected counts from the earlier all-files scan. The source count changed from 1,847 to 1,647 and the registered object count from 1,646 to 1,959. `eastern_europe_city_center02_large` resolved uniquely because the index omits the duplicate file.

The review identified four groups that needed different handling during map restoration.

| Records | Expected behavior |
| ---: | --- |
| 3,912 | Warn and skip unknown objects. Their files were absent from the index or their translations were commented out. Only 182 translation entries were active. |
| 7,879 | Defer objects whose class changed for replacement after loading. A failed replacement produces a warning. |
| 106 | Continue reading kingdom resources after an unknown ID such as `ipcs`, with a warning. |
| 1 | Use an empty cost list for `hires_desert_horizon` in `cutscene_short_03`. It has no economy component. |

The catalog change still awaited sign-off. The restoration team's separate template tests also needed review for a possible setup error.

## Round 2 on 2026-10-15

- **794 character records.** The saved variant selects the animation set, with the base set as fallback. Checks covered cows, donkeys, sheep and infantry. Restoration still needed to use the selected set.
- **168 inventory records.** The checks established slot order and counts. A US carrier has six Corsair fighters followed by two bombers. Restoration still recorded only whether inventory was empty. Nonempty organization behavior lists remain unsupported and were absent from the shipped data.
- **Terrain and other definitions.** The catalog covered 47 tags plus terrain variations. All 68 variation and biome translations loaded without errors. Lookups apply a translation once, so chained names can remain unresolved.
