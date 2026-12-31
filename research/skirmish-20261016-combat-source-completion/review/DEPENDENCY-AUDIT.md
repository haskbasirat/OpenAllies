# Which game data affects combat values?

The review asked whether preparing upgrades, affiliations, construction
layouts or placement choices changes the inputs used to calculate combat
values. Nine scenarios ran in both the original and v14 releases at three
precision settings, for 54 cases.

## Findings

None of the cases changed the combat inputs or previously calculated values.
The cases included repeat upgrades, duplicate affiliations, existing model
references, construction layout choices and repeated placement choices.
A separate check covered eligibility rules for all 24 object types.

These steps still matter elsewhere. For example, construction choices depend
on affiliations. The findings do not justify skipping those steps during a
full game start.

## What a complete comparison requires

- Include every eligible definition. Random actors can appear as children,
  and repeated entries can contribute more than once.
- Use consistent game data for shared abilities, upgrades, health, defense,
  movement, organization, inventories and settlement sizes.
- Check all ten effective numeric settings and the active precision and
  profile settings. An unknown setting for exporting combat values leaves
  that part of the comparison unresolved.
- Compare the averages before comparing each unit's final value. A value of
  zero and a value the game has yet to calculate have different meanings.

The author's preliminary count found inputs for all 1,028 definitions at
one precision setting. Of these, 212 had a Performer component and 155 qualified
for the averages. That count showed input availability only. The earlier
ten-definition sample could not establish the final values for the full set.

The audit assumed successful allocation and valid relationships between
definitions. It did not verify failure recovery, full startup or combat
during a live battle.
