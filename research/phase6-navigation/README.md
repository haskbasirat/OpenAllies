# Phase 6 route planning

The checks covered finding a reachable endpoint, building waypoints on a supplied tile grid and deciding whether to continue or retry a move.

| Check | Runs | Cases covered |
| --- | ---: | --- |
| Endpoint adjustment | 258 | Map boundaries, blocked destinations, retries and fractional positions |
| Waypoint construction | 159 | Turns, blocked shortcuts, partial routes and destinations within the starting cell |
| Movement planning | 249 | Retry limits, turning space, changes of target and changes during planning |
| Complete tile routing | 72 | Searching a grid with fixed obstacles and producing the final route |

Each set covered three precision settings. The complete routing cases matched the expected outcome, waypoint data, route state and order of collision checks.

## Findings

When a destination is blocked, a route can end at a nearby cell center. A route that reaches the requested cell uses the requested coordinates. Even two points in the same cell can require a waypoint. A blocked shortcut preserves an intermediate turn.

A search limit can affect which partial route is returned. Invalid routes, loops and adjustments that make no progress produce errors. Some errors leave earlier route changes in place.

## Scope

The complete routing tests used fixed obstacles, no moving actors and no regional routing. They did not establish live collisions, map loading, region connectivity, movement cost modifiers or behavior in a full battle. Tile search and spatial checks are documented separately in `research/phase6-pathsearch` and `research/phase6-spatial`.
