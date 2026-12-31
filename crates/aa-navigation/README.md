# aa-navigation

This crate manages paths, prepares movement and searches tiles and regions.
The caller supplies the world topology, region lookup, actor state and
collision responses.

## Find and follow a route

- `endpoint` adjusts a destination and clamps it to the map interior.
- `region_search` explores a region graph in order using cached or geometric
  distances. `region::prepass` turns the resulting chain into type-2 waypoints.
- `search` visits tiles in a defined neighbour order and records predecessors
  on first discovery. `materialize` builds an owned path and smooths it with
  ordered line-of-sight checks using `aa-spatial`'s `tile_walk`.
- `solver` combines endpoint adjustment, search and path construction. It
  accepts a region prepass and handles cleanup when a search fails.
- `OwnedPath::assign_from`, `clear_nodes` and `prune_kind2_tail` manage nodes
  and path metadata. Tail pruning uses the signed type-2 count. Borrow the
  source and destination separately.
- `activate_move` activates the movement state. `move_path_event` handles
  ordinary and formation path events.
- `action_go` checks for arrival at the prepared node, selects mode and
  speed, adjusts the waypoint, requests movement, draws once from the
  shared random stream and schedules the timer.
- `result_plan` tracks retries, turning, collision-directed continuation,
  and whether to solve again, offset the path or resume movement.
- `formation_follow` controls speed when mode 3 passes the
  `formation_ready` check. It considers slot lag, path lengths, catch-up
  speed and the mover's speed limit.

## Integration and errors

`MoveState` and `ActorState` use XY coordinates and binary32 values.
Pass the precision and current `GroupSpeedMinimum` and `MoverCatchupSpeed`
settings through `ActionContext`.

Implement `NavigationWorld` for activation, organization, formation,
geometry, eligibility and scheduling. `begin_mover` can pass the converted
`MoverRequest` to `aa-movement`. The caller in `action_go` ignores its
boolean result. Use the shared world stream for `next_world_random_u32`.
A separate seed or rounded floating-point draw changes later decisions.

Invalid references and allocation failures return errors. Prior changes
and callbacks remain in place, so automatic retries can repeat effects or
consume additional random draws.

The formation speed checks cover 498 reference cases. See
`research/phase5-navigation/README.md`, `research/phase6-navigation/README.md`
and `research/phase8-movement/README.txt` for test coverage and dependencies.
