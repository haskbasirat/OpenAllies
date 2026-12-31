# Camera projection checks in Axis & Allies

The comparison checked how a scene is framed in perspective and orthographic
views. It also checked how near and distant objects are ordered in depth.
All **768 pairs** of results agreed between the original game and v14.

## Coverage

The tests used 256 inputs across two releases and three precision settings,
for 1,536 results.

| Cases | What was checked |
| ---: | --- |
| 160 | Forty viewing ranges, each tested in both projection modes and with two horizontal framing choices |
| 92 | Which earlier results remained when a required step could not finish |
| 4 | Whether a change to depth information affected later results |

The input viewing ranges stayed unchanged throughout. Both focused tests
passed. They also checked how OpenAllies handles invalid numeric input and
a view with zero width. The review did not establish how the original game
handles every such error.

The focused code quality check finished with three existing warnings in
other areas. It reported no new projection warning.

## Limits

The comparison used fixed framing choices. It covered finite values in
the supported range and excluded overflow and other rounding modes.
It did not draw a scene or verify the game's default field of view,
widescreen framing, hidden objects, mouse selection, Windows scaling or
recovery from a graphics device failure.

The work followed a separate Kohan II reference review. No Kohan patch or
vendor SDK implementation was copied. The inspection camera, user settings,
original assets, saves and released builds were unchanged.
