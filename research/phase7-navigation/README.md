# Routes on saved maps

All 80 maps inspected contained saved region connections and used world versions 21–28. The checks covered which region contains each point, which regions connect and how a route crosses the map.

## Findings

- Where region rectangles overlap, the last saved rectangle determines the tile’s region. The order of neighbors can decide between equally good routes.
- The primary island is the largest eligible land area. Equal areas keep the earlier choice. Points beyond the map return no region, while invalid regions inside the map produce an error.
- Loading region data prepares the map for pathfinding. Computer players still need to complete [startup](../phase7-readiness/) before using it.

## Checks

Three Rust tests compared the 80 maps’ regions, neighbor order, distances, tile assignments, primary islands, point lookups and data consumed. They also checked route results and rejected every truncated version of the small test inputs.

Another 21 constructed cases covered duplicate links, overlaps, disconnected areas, disabled routing and repeated distance entries. Across 36 consecutive route searches on Berlin, Crete and Midway, routes and search state matched the reference. Both sets of checks used three precision settings.

## Limits

These checks used saved map data and supplied the AI readiness state for route searches. Rebuilding connections for worlds older than version 17, handling terrain edits, checking bottlenecks, maintaining a route cache and integrating live collisions remained separate tasks. Full startup, game restoration and complete matches were outside this check.

The original maps, game files, saves and releases remained unchanged.
