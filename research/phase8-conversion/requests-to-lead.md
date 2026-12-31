# Phase 8 map conversion

On 2026-10-15, the map restoration review found 7,879 objects across 27 maps whose saved class differed from the current definition. All 7,879 qualified for conversion. The checks on decoded placements and saved records agreed in every case.

## Expected map results

The loader should defer replacements until the map has loaded. Creating them in their original queue order keeps random choices for appearance and scale in sequence.

- 7,878 trees, grasses, hedges and walls should become new scenery objects.
- In `TrailerMaps/axis08_sealion.RMP`, `london_bridge` (saved ID 8089) now refers to an actor. Replacement should produce a warning and leave the bridge out. The map can still load.

The saved variant influences appearance. The replacement keeps its requested ID, position and facing, and starts with an empty name. Unsupported data versions still stop loading.

## Coverage and remaining work

All 10 conversion tests passed. Two require local game data through `AA_GAME_ROOT`. Round 2 included four tests for creating new objects. These checks did not establish complete restoration of all 27 maps.

The restoration and definitions teams still needed to connect placement, visibility, scheduling and missing object details such as shape, city status and update delay. Actor creation also needed all 31 component factories for reinforcements, summons and construction.

The Rust section index can grow beyond 65,536 entries. The save and network formats still use 16-bit object slots, with a limit of 32,768 live IDs for new allocations.
