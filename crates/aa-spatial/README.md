# aa-spatial

Use `aa-spatial` to calculate ground heights, snap a candidate to a grid,
commit an actor position and find overlaps. The caller supplies the actual
terrain, collision responses, tile updates and navigation policy.

## Position updates

- `query_actor_height` selects a height source, clamps the cell, checks its
  eight neighbours and applies the deterministic offset for kind 1.
- `snap_half_cell` snaps X and Y with different reciprocal precision. It
  requires a positive finite cell size and floor results that fit in `i32`.
- `commit_position` takes a distinct candidate buffer, snapshots shapes,
  updates tiles, stores the position and sends notifications in order.
- `move_ground` combines the three steps. It queries height at the actor's
  **old XY position** before snapping or committing the candidate.

`Actor` and `Cell` carry binary32 values as `u32`. Use `f32::to_bits` and
`f32::from_bits` at API boundaries. Supply `Precision` and prepare the
`TerrainGrid` from the actual map and definitions.

Implement `World` for height samples, shapes, tile changes, position
notifications and presentation updates. Height callbacks return
`aa_numeric::Binary` to preserve intermediate precision. Callbacks may
change actor state. Keep grid and settings stable for one call.

`move_ground` returns an error for an undefined height when flag 12 is set
without flag 21. Invalid numeric values and grids also return errors.
Propagate them through `aa_movement::GroundWorld`, including
`move_on_ground`, and stop scheduling on failure. Prior state changes and
callbacks remain in place. Do not automatically retry a failed update.

## Terrain, traversal and overlap

- `height_layers::HeightLayers` connects the base and overlay samplers.
- `tile_walk::TileWalk` visits candidate cells in order within the caller's
  budget, handles boundaries and filters out-of-bounds cells. The caller
  decides passability.
- `overlaps` finds overlapping shapes and refreshes an actor's overlap list.

## Tests

The 504 ground-position cases cover 24, 53 and 64 bits of precision, query
flags, boundaries, current and neighbouring cells, callback mutations,
shape snapshots, presentation suppression and half-cell rounding. Original
game files are read-only inputs. The overlap checks cover 2,304 queries
and 576 refreshes. See `research/phase5-spatial/README.md` and
`research/phase8-movement/README.txt`.
