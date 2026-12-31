# Zone and visibility checks during map loading

These checks covered the starting state of map zones and when visibility
changes require an update on screen. They also checked that fog settings,
units and zone information belong to the same map.

Nine setup cases and 24 display cases ran in both the original and v14
releases at three precision settings, for 66 runs. One phase skipped the
view check. In other phases, a present view had to be checked again before
requesting a display update.

The first comparison found a mismatch in how often the view was checked.
It was corrected before the final run. The test assumed successful setup
and stopped before the required display update. Full zone behavior, world
startup and a playable battle still needed separate tests.
