# Placing newly created units

17 October 2026 · In progress

This check concerns units created during a mission, which enter the world differently from units restored from a save. It covers the unit's initial height, its footprint on the terrain and overlaps with other objects.

The existing creation test and build checks for placement and footprints passed. Earlier attempts to run the new tests stopped at compilation. The new placement test and a repeat check for saved units were still pending.

The planned test places a unit in a tutorial that stopped during loading. It cannot establish that a mission creates its own units correctly. Visibility, relationships, area effects and a successful start still needed verification.
