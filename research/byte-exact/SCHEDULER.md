# The timing of Berlin's first recruits

**25 October 2026.** In the original Berlin recording, three recruitment
orders had the same deadline, 25.0625 seconds into the battle. Two recruits
appeared on step 402. The German recruit appeared on step 403. At 16
steps per second, the gap was just 62.5 milliseconds.

OpenAllies reproduced that sequence in a focused test. The replay then
agreed with the original on the number of random choices associated with
those recruits at each of the two steps. The review also covered 69
separate timing examples from the original game.

## Where the two games first differed

The table shows the first simulation step with a difference in each
part of the battle. A higher number means the games agreed for longer.

| Part of the battle | Earlier test | Follow-up test |
| --- | ---: | ---: |
| Economy | 402 | 458 |
| Supply | 1 | 715 |
| Fog of war | 402 | 489 |

The next economy difference involved a truck stopping, and the supply
difference coincided with a deployment in place. Visibility still
depended on where a regiment stood relative to its leader.

The results apply to the opening of one Berlin recording. They leave
movement, combat, construction and scripted missions to separate tests.
The [November Berlin review](PARITY-CENSUS.md) covers later progress.
