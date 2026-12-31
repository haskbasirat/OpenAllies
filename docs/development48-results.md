# OpenAllies Development 48 test results

Windows checks, 30 December 2026

Development 48 changes how the game draws weapons, lighting and the Modern selection box. Combat rules, damage, firing rates and the area used to select troops are unchanged.

## Automated checks

| Test run | Result | Coverage |
| --- | --- | --- |
| Desktop game | 515 passed, 0 failed, 0 ignored | Includes turret movement, target tracking, lighting, the Modern selection outline and older settings files |
| Legacy options | 2 passed, 0 failed | Two focused checks for control layout, presets, saving, cancelling and restoring defaults |

The turret checks cover crossing zero degrees in both directions, stopping after a turn, returning to view after time off screen and rewinding. They also cover barrel elevation on a slope and a unit with separate air and ground targets.

The Modern selection test checks a two-pixel outline at 720p and 1080p and a four-pixel outline at 2160p. The settings test loads a file containing the retired `volumetric_atmosphere` option. Saving it again drops that key and keeps the chosen brightness, night lights and ground marks.

## In-game comparisons

- **Crete.** [Watch both recordings at quarter speed](https://playopenallies.com/openallies#development-48). Follow the anti-aircraft gun as it aims upward. The flash now appears at the barrel tips.
- **Troop selection.** [Compare the selection boxes](https://playopenallies.com/openallies#selection-48) on grass at Market Garden, snow at Stalingrad and the Berlin night map. We checked both interfaces on all three maps. The Modern box has a bright inner edge and a dark rim. Legacy keeps the original blue fill.
- **Interface scaling.** We captured the game before, during and after a drag with Modern at 75% and 125% interface scale and Legacy at 100%.

These counts cover the Windows game and options checks. The [Development 47 results](development47-results.md) document the earlier multiplayer, recording and independent AI tests.
