# Phase 4 ground movement

The checks covered starting, stopping and taking a single ground movement step. The original game and v14 were the comparison targets.

## Observed behavior

- A higher requested speed takes effect gradually. A lower speed takes effect immediately. The terrain minimum of 0.5 applies to a positive terrain speed limit. A unit can still move more slowly.
- The starting arrival radius is 0.1 in `Game/SVars.tgi`. During movement, the near-destination check uses a separate squared-distance threshold of about 0.0001.
- A unit moves along its current facing as it turns toward the destination. Crossing the target can count as arrival even before the unit finishes turning.
- A collision can pause movement and set the reported speed to zero while preserving the current speed and position. The ground height for a successful step comes from the previous horizontal position.
- A target may come within range before the step, based on its shape, or after the step, based on its center.

## Validation

All four movement tests passed. The initial 186 cases spanned three precision settings. The extended set contained 297 runs, including 37 additional turning scenarios per setting. At 53-bit precision the complete step comparison covered 53 straight and 37 turning scenarios. With overlapping tests counted once, the 276 comparisons represented **223 distinct cases**.

Cases included gradual and immediate turns, locked facing, collision while turning, overshoot, terrain limits, target range and different time intervals for acceleration and displacement. The evidence is recorded in `movement-evidence.json`. The separate path dependencies are listed in `actiongo-chain.json`.

Turning was validated only at 53-bit precision. The checks supplied collision, terrain and target information. They did not establish live pathfinding, formation planning, falling, aircraft movement or the complete movement schedule. Invalid values and unsupported modes are rejected. An error can leave earlier movement changes in place, so an automatic retry may repeat part of a step.
