# Getting a moving unit back on its path

The checks covered turns, forward movement, collisions and recovery after a unit leaves its route. A recovery can remove several leading path points. The order of the replacement points matters for the next turn.

A failed movement request keeps changes that already took effect and cancels the remaining steps. Retrying automatically could repeat those changes. The failure checks also verified that no later random draw or timer update ran after a stop.

## Checks

- **348 turn calculations** covered three precision settings and both initial precision flag states.
- **219 movement cases** covered 102 movement and collision decisions, 27 partial recovery sequences and 90 complete recoveries.
- **255 earlier path and movement cases** were rerun against their existing expected results. The checks included failure at each step that could report an error.
- Seven trigonometry tests covered angle calculations, state preservation and unsupported inputs. Four navigation tests and two continuation tests passed. The focused Clippy checks passed as well.

## Limits

The turn calculations support finite inputs, rounding to nearest and a limited range of small angles on x86-64. Other inputs can produce errors. Precision throughout a running game was outside this check.

Live movement still needs formation and group state, unit timing, collision and clearance checks, visibility, avoidance, waiting and route planning. A clear destination alone does not establish that a unit can travel the whole path. Following a moving target is a separate case.

The tests used controlled world conditions. They do not establish full-match or multiplayer behavior. Independent review remained separate. The original game, assets, saves and release files were unchanged.
