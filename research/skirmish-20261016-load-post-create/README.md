# What happens after a saved object loads?

Saved objects skip ground painting and city creation at this stage. Empty
effect lists can finish without displaying anything. Finding an effect in
the game data does not establish that it was played.

The original and v14 checks passed at all three precision settings. They
covered 156 loading cases, six empty creation effects and six further checks
of effect lists and existing objects. A repeat run of the 120 unit and
kingdom cases preserved changes made before a later failure.

Earlier attempts included failures. Both final focused tests passed.
The first tutorial02 kingdom had no initial properties and all six effect
lists were empty. It stayed unchanged at each precision setting.

This example skipped an earlier initialization step. It cannot show that
new properties are added correctly, a kingdom finishes registration,
visible effects play or a whole map becomes ready.
