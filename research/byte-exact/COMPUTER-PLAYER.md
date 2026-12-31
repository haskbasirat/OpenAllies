# Computer opponents in Southern Europe and Berlin

A replay can match every recorded move even if a computer opponent would
have chosen a different move. These early tests asked both questions
separately. The Berlin comparisons include a 2 November 2026 snapshot.

## Southern Europe

In one 660-second game, Chuikov faced an idle human player. At all 23
decision points, the two games agreed on how many research, recruitment,
exploration and regional defence goals the commander considered. They
shared 264 combat goals. Six appeared only in the original and one only
in OpenAllies.

The priority assigned to a goal could still differ. The median difference
in base priority was 4.8%, rising to 19% at the 90th percentile. Regional
defence accounted for much of the gap. The cause was still uncertain.

In four more games, OpenAllies made its own decisions on the same map.
Changing the computer player's starting seed changed when it recruited
and how quickly it took cities.

| Event | Original | Seed 1 | Seed 2 | Seed 3 | Seed 4 |
| --- | ---: | ---: | ---: | ---: | ---: |
| First regiment ready | 76 s | 75 s | 75 s | 165 s | 75 s |
| First attack order | 90.4 s | 90.1 s | 90.1 s | 180.1 s | 90.1 s |
| First city taken | By 150 s | 114 s | 140 s | 208 s | 117 s |
| Third city taken | By 240 s | 495 s | 214 s | None by 660 s | 196 s |
| Recruits in 660 seconds | 9 | 8 | 8 | 7 | 9 |

With seed 3, the commander saved for a mechanized headquarters instead of
buying an early regiment. The live games also exposed a problem with
repeated formation orders to moving regiments, corrected during this round.

## Berlin

Over 4,000 simulation ticks, the commanders often chose the same kind
of order as the recording. Some also picked the same target. Two
commanders issued some orders one tick late.

In a separate four-computer battle, the original game played back
recordings made by OpenAllies. Early attempts passed 28 checkpoints.
One later recording passed 77 of 88 before a difference associated with
an ammunition truck's movement. A different choice of deployment sites
reduced the score to 40 of 88. An HQ truck reached the same location in
both games, but only OpenAllies let it deploy there.

## Limits of the comparison

The map alone does not determine the computer player's choices. The AI
has a separate starting seed. Older recordings also lack enough timing
information to establish the exact moment of every decision.

Only results based on the starting conditions alone count toward an
independent decision match. Tests using an estimated start time, measured
frame timings or the original commander's decision schedule answer
different diagnostic questions. They do not count toward that score.
