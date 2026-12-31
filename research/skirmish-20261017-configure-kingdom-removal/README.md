# Removing an unused kingdom during map setup

17 October 2026

Firefight attempt 7 reached the removal of an unused kingdom after two teams and seven kingdoms had initialized. Attempt 9 stopped during supply setup. In attempt 10 the game removed the kingdom and completed configuration. A later unit still referred to that kingdom and stopped the load.

The original game and v14 comparisons covered 66 kingdom-removal cases, 54 player-assignment cases and 42 cleanup cases. The checks confirmed that removing a commander clears its list of summoned units without destroying the units themselves.

Both focused tests passed, including one that checked what happens when cleanup fails partway through. Four checks for processing queued removals, two for ownership and one for scheduled updates also passed. The results cover setup through kingdom removal only.
