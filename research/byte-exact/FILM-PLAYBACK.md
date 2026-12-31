# Watching and sharing battle recordings

**1–2 November 2026.** These tests compared playback in the original
game and in an early OpenAllies client. A film records orders. For the
battle to unfold the same way, both games need the right starting
conditions and must agree at each recorded checkpoint.

## Watching a film

In the original game, the viewer started as an observer with the whole
map visible. Switching to a player's perspective showed that side's fog
of war. Pausing, changing speed five times and switching perspectives
did not interrupt the tested films. The speeds observed ranged from 18%
to 200%. The tests did not reach either extreme of the configured range.

At the end of a short film, the original displayed **End of Film**
after 17.1 seconds, within a tenth of a second of the expected time.
It offered **Exit to Scoring** and **Keep Watching**. In a separate
test with a deliberate mismatch, it stopped reading orders, displayed
**Out of Sync with Film** and went to scoring after confirmation.
The battle could continue behind the message.

The OpenAllies test client warned about the first mismatch and allowed
playback to continue. This let us check the controls and end screen even
when the battle had changed. Events after that warning can differ from
the recording.

## Playback in OpenAllies

Of 16 runs, 14 reached the end screen. Two long Southern Europe runs
reached the test time limit. No run crashed or stalled. Other builds
were running on the same computer, so the frame rates from this test
are unsuitable for performance comparisons.

| Selected recording | Checkpoints matched | First different tick |
| --- | ---: | ---: |
| Southern Europe, short | 15 / 15 | None |
| Southern Europe, longer | 5 / 630 | 140 |
| Alaska | 13 / 88 | 283 |
| Market Garden, short | 0 / 15 | 40 |
| Mountain Pass | 171 / 732 | 3,482 |
| Berlin, combat | 123 / 1,187 | 2,726 |
| Tutorial | 0 / 135 | 30 |

On the short Southern Europe film, the camera views lined up to within
one pixel. The minimap and visible terrain agreed. One resource reading
differed by one unit in screenshots taken at different times.

The tests confirmed that OpenAllies reported missing maps and incompatible
versions or builds. One mod recording opened with its own game data.
Another recording failed after moving to a profile with different data.

## OpenAllies recordings in the original game

On 2 November, the original game opened a Berlin battle between computers,
a Berlin battle with human orders and a random Southern Europe game.
The computer-only Berlin test improved from 28 to 77 of 88 matching
checkpoints, then differed at tick 1,326. Southern Europe matched 24
checkpoints before a difference at tick 425. The human player's Berlin
recording played through tick 475 before losing sync.

In a separate OpenAllies test, a scripted El Alamein battle matched 39
of 40 checkpoints on replay. The last check failed at tick 678. Other
tests ran for 64,000 ticks on a fixed map and 16,000 on a random map
without that failure.

## What remained open

The original game's mouse-only controls and sound were outside the live
test. Questions remained about terrain detail, tree shadows, script
events, saved battles and the starting forces in strategic campaign
recordings. A recording opening successfully is only the first check.

See the [62-film survey](FILM-CORPUS.md) and
[computer opponent tests](COMPUTER-PLAYER.md) for separate results.
