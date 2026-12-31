# Phase 6 regional routes

These checks used supplied connections between map regions to plan intermediate waypoints before tile routing. A review of 80 maps found terrain, height and actor data. It did not establish that the maps contain a separately named region or passage section.

## Results

- **Region search.** The comparison covered 32 cases at three precision settings, for 96 runs. These included cycles, equally ranked routes, reversed neighbor order, saved distances, inaccessible regions, search limits and unavailable routes. A separate Rust test checked failure when the queue limit left no usable route to the goal.
- **Waypoint preparation.** The comparison covered 56 cases at three precision settings, for 168 runs. Route lengths ranged from zero to eight regions. Cases included failed and partial searches, blocked or directly reachable regions, coincident centers and adjusted endpoints.

The order of neighboring regions can affect which route is chosen. The search limits depth to 255. A failed search leaves the existing path unchanged, while a partial result can still supply waypoints. A later endpoint adjustment can fail after waypoints have been added.

In the example route `[0, 1, 2, 3, …, goal]`, the first region checked for a waypoint is region 2. A blocked region or one directly reachable from the start is skipped. Existing waypoints remain on the route.

## Limits

The tests did not establish how a loaded map creates its region connections, how a world position maps to a region, or how moving units affect these routes. Cached distances were covered. Complete cached routes were outside this phase and are documented separately in `research/phase8-movement/native-route-cache-findings.json`.
