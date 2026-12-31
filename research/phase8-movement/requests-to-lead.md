# Phase 8 movement and formation checks

Movement, pathfinding and formation agent · Rounds 1–3

The map checks covered all 80 shipped maps. Regiment and aircraft movement
had separate tests outside a live battle.

## Results

| Check | Finding |
| --- | --- |
| AI map regions | The region layout matched all 80 maps at 53-bit and 64-bit precision. The 24-bit results differed. Ten older maps needed a historical maximum rectangle width of 27 or 28. |
| Water areas | 417 runs covered water boundaries, blocked tiles and terrain painting, including 30 flood fills on shipped maps. |
| Aircraft movement | The movement step matched 1,281 cases. Flight planning and the start and end of a flight were separate tasks. |
| Regiment movement | Recorded cases covered group movement, orders to members and returning to a formation slot. The live battle had yet to use these behaviors. |
| Terrain speed | A positive terrain speed limit has a minimum, normally 0.5. The current terrain and its modifiers must supply the actual limit. |

The world uses one random sequence for movement and formations. Reordering
path decisions can change later outcomes. No parallel path solver was in use
at this checkpoint.

## Remaining work in the battle

- Ground movement still needed falling, suspension, arrival and collision
  checks alongside the terrain speed limit.
- Formation changes needed the current leader, members, layout, paths and
  catch-up speed. A missing leader stops the movement request.
- Aircraft still needed flight legs, follow planning and formation cleanup.
- Map loading still needed region limits, primary island selection and water
  area counts. Terrain brushes and random maps needed separate coverage.
  The warning at 4,096 rectangles does not limit the map to that size.

## AI and placement

The Phase 7 saved goal format stayed compatible. Only goals with no linked
actors could be transferred without a roster. A linked goal still needed
its actual roster. Missing members could not be inferred from the count.

Placement and local paths still depended on live structures, nearby units,
collision rules and the last path calculation time. The [integration backlog](../phase8-integration-backlog.md)
tracks these shared tasks. See also [simulation precision](../phase8-tick/fpu-precision.md).
