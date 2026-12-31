# The first replay comparisons

**24 October 2026, with follow-up observations on 25 October.** This
historical review identified the first battles suitable for comparing
OpenAllies with the original game. It predates the
[larger survey of 62 recordings](FILM-CORPUS.md).

## Starting evidence

All three available films were random Southern Europe games in the
chaparral landscape. Each had an idle human and one computer opponent.
The recordings included the computer's orders. The longest contained
229 guard orders, 49 retreats, 30 formation changes, 27 attacks on
targets and one bombardment.

| Recording | Game steps | Recorded checkpoints |
| --- | ---: | ---: |
| First | 10,711 | 630 |
| Second | 5,037 | 294 |
| Third | 256 | 15 |

With provisional assumptions, the team could read all orders except one
at step 486 of the second film. The first test used the third film's seed
and players, with **no recorded orders played back**. None of its
15 checkpoints matched. Already at step 17, the original had recorded
30 events and OpenAllies had recorded 19.

That baseline could not establish how well units fought or moved.
The starting maps could differ, and the computer opponent's decisions
could differ even on an identical map.

## What needed separate tests

- **Fixed maps.** A battle on a shared map could answer whether
  recruitment, production timing, money and supplies agreed before
  testing movement and combat. The [Berlin results](PARITY-CENSUS.md)
  document that comparison.
- **Random maps.** Matching the starting terrain and objects was a
  separate question from matching the ensuing battle. See the
  [subsequent map comparisons](NEXT-ROUND.md).
- **Computer opponents.** Replaying a recorded order says nothing
  about whether the commander would independently choose it.
  See the [decision tests](COMPUTER-PLAYER.md).
- **Campaigns.** The 26 missions used 79 distinct kinds of scripted
  event across 3,993 instances. Reviewing their coverage could not
  establish that a player could finish each mission. See the later
  [campaign tests](MISSIONS-CAMPAIGN.md).

At the time, the review also left multiplayer compatibility, resuming
saves, strategic battles and scenario editing open. The
[project overview](../../README.md) covers more recent releases.
