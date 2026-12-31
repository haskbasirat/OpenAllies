# Registering saved objects

The checks covered how loaded objects become available by name and how
the game tracks areas, cameras, teams and available cities. Registration
order can differ from object number order. A team may occupy its own slot
again, but a different team claiming the same slot causes an error.

## Results

The tests used 69 inputs across the original and v14 releases at three
precision settings. The 414 registration cases had three outcomes.

| Outcome | Cases |
| --- | ---: |
| Registration completed | 246 |
| A required operation was unavailable | 162 |
| A conflicting team claimed an occupied slot | 6 |

Another 36 runs covered six starting team counts. The saved count determines
how many team slots exist. Duplicate city entries can still be added after
a warning, and the warning state can persist between maps.

The Kursk check used real unit, kingdom and team records. It confirmed that
earlier name changes survived a stop at the missing unit registration step.
Kursk supplied no unmodified area or camera examples, so those cases used
separate test inputs.

## Limits

These checks assumed stable object identities and names containing only
basic ASCII characters without embedded nulls. They did not cover removing
objects, restoring groups, all effects on the map, AI updates, a playable
skirmish or multiplayer.

The original game supplied the reference behavior. No Gamebryo or Kohan
implementation was incorporated.
