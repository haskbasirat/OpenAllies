# Development 10 · Camera tracking and zoom

The tests checked what happens when a target moves outside the map, tracking is disabled, the map size is unavailable or the camera changes height and zoom. One unusual reference behavior mattered here. When only the map height changed, the tracking bounds could keep the previous height.

Two focused tests covered **123 paired cases** from 246 runs across the original game and v14 at three precision settings. The final combined camera suite passed all 8 tests. Earlier runs using an outdated test setup were excluded.

The tests used controlled camera and map dimensions. Actual terrain heights and the final camera update in a running game still needed verification.
