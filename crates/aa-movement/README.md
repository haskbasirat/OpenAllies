# aa-movement

Use this crate to move an actor along a prepared route. The navigation
system must first supply a path node and adjusted waypoint. Sending an
actor's move command directly to `begin_ground_motion` bypasses path
selection. The caller also schedules the updates.

## Ground movement

- `begin_ground_motion` checks falling and activation, sets the destination
  and direction, checks the arrival radius and schedules movement. A nearby
  destination clears current speed but keeps the requested speed and multiplier.
- `stop_ground_motion` applies the stop flags to speed and scheduling and
  returns a `Result`.
- `ground_step` turns, accelerates, applies terrain and speed limits, checks
  target crossing and collisions, commits the position, then notifies Mind
  and Character in order.
- `ground_step_original_pc53` uses `OriginalTurning53` and the angle and
  rotation operations in `aa-trig`. It rejects other precision modes before
  changing state or calling the world.
- `ground_step_original` accepts all three precision modes. Supply the
  pending precision flag explicitly. For other turning behaviour, implement
  `GroundTurning` and pass it to `ground_step`.

`MoverState` and `ActorMotion` use XY ground coordinates with Z up.
`StepContext` separates the acceleration time step from the turn and
displacement interval. Supply the arithmetic precision explicitly.

Implement `GroundWorld` for activation, target checks, shape and collision
queries, scheduling, Mind callbacks and spatial updates. Callbacks can
mutate state that later operations read. All callbacks can fail. Propagate
errors to the caller. **Do not automatically retry a failed step.** Earlier
state changes and external effects remain in place.

## Related operations and checks

- `mover` handles suspension, arrival and failure stops, overlap refresh,
  ground and aircraft dispatch, turning, speed and turn limits, launch
  speed and falling state after loading.
- `falling` starts and updates falls, commits poses, normalizes vectors
  and clamps positions to the map interior.
- `formation` handles slot positions, reassignment and leader changes.
  Direction selection uses 2,048 possible directions at 53-bit precision.

Reference cases exercise these modules at 24, 53 and 64 bits of precision.
For coverage and limitations, see `research/phase4-movement/README.md`
and `research/phase8-movement/README.txt`.
