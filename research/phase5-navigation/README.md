# Phase 5 following a prepared route

The checks started with a route already supplied to a unit. They covered copying and clearing paths, accepting ordinary and formation movement, approaching waypoints and deciding when to check again.

## Findings

- A copied path remains independent of its source. Shortening a route can remove different waypoint types until the required region waypoints have been removed.
- Ordinary and formation movements have different eligibility checks. A rejected activation can leave destination and speed changes in place.
- The tests covered arrival at a waypoint, passing it, turning at the final point and catching up with a formation. The settings file supplied `GroupSpeedMinimum` of 1 and `MoverCatchupSpeed` of 1.75.
- Starting movement uses one random draw for the next check's delay. Rejection or arrival uses none. An empty route or stopped group schedules another check after one second.

## Results and limits

The comparison covered 85 cases at three precision settings, or 255 runs. These included 20 fractional-coordinate cases, nine cases where state changed during a movement request, and three checks that copying a path onto itself had no effect. Two additional tests covered independent copies and invalid inputs.

`navigation-evidence.json` identifies the evidence. The six cases in `client-samples.json` are diagnostic examples only.

The checks excluded path search, formation planning, collision resolution, the full unit decision cycle and live scheduling. Invalid paths and missing required data produce errors. Earlier state changes or random draws may already have taken effect when a request fails.
