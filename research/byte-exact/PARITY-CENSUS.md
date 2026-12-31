# Berlin replay accuracy, 1–3 November 2026

The first Berlin 2v2 recording lasted 4,539 simulation steps and
contained 266 checkpoints. OpenAllies went from 28 consecutive matches
to **140 of 266** by the end of this test period. Tests of a
longer Berlin battle belong to a [different set of recordings](FIGHT-FILMS.md).

| Test milestone | Matching checkpoints from the start | First different step |
| --- | ---: | ---: |
| 1 November, after resolving the recorded orders | 32 | 561 |
| First truck deployment | 58 | 1,003 |
| Regiment movement | 85 | 1,462 |
| Troops catching up to their formation | 93 | 1,598 |
| Members returning to their regiment | 106 | 1,819 |
| 3 November, fifth round | 140 | 2,397 |

These are results from different revisions. Several parts of the game
changed between tests. The figures show where progress occurred without
attributing each improvement to a single change.

## What changed

- **Production and deployment.** Production queue lengths, deadlines and
  pauses already matched in all 1,617 samples from the first survey.
  A truck deploying one step early could still change the first moment
  a building provided supplies and the amount of money held later.
- **Movement.** The first survey found differences as early as the
  first truck's turn. Later tests uncovered soldiers taking formation
  orders while still detached from their regiment. By 3 November the
  first observed movement difference was at step 2,336. A soldier moved
  faster than in the original, before the checkpoint failed at 2,397.
- **Terrain and visibility.** Ground heights agreed at 60,000 test points
  on each of four maps. On 2 November the first remaining fog and supply
  differences appeared at steps 1,600 and 1,784 respectively. Both
  followed differences in unit position.

## Why the score has limits

The Berlin recording contained no combat damage or deaths, and the
survey did not measure morale. It could test deployment and movement
but gave little evidence about fighting.

A short Market Garden recording reached the end with all 15 checkpoints
matched. On a separate Southern Europe random map, all 32 checkpoints
within the available comparison matched. Even there, the second village
changed hands at step 2,162 in OpenAllies and 2,160 in the original.
An unbroken checkpoint score can still miss a small timing difference.

For the other maps, see [combat results](FIGHT-FILMS.md) and the
[random map tests](NEXT-ROUND.md).
