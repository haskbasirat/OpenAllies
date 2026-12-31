# After Development 21

This historical review covers the work left open on 25 October 2026
and follow-up tests on 2–3 November. For current release information,
see the [project overview](../../README.md).

## Random maps on 2 November

All 12 maps tested with the standard v14 data matched the original
at the start of play. Objects, terrain heights, tiles and the final
random state all agreed. Subsequent orders could still change the
outcome. In one battle a truck recovered from a turn two simulation
steps later than in the original.

| Starting data | Recordings | First checkpoint matched | No difference through the end or 4,000 steps |
| --- | ---: | ---: | ---: |
| Standard v14 | 12 | 12 | 2 |
| Mod 1 | 5 | 0 | 0 |
| Mod 2 | 8 | 1 | 0 |
| Mod 3 | 4 | 1 | 0 |
| Mod 4 | 7 | 5 | 3 |
| Mod 6 | 4 | 4 | 0 |
| Original data unavailable | 3 | Unable to test | Unable to test |

One standard recording matched all 15 checkpoints to the end. Another
matched all 235 through the test limit. The mod tests lacked equivalent
full-map comparisons. One Mod 2 recording agreed on the starting random
state. Two Mod 4 recordings came from a different version. None of
the 43 recordings tested maps with heroes.

## What still needed testing

- **Controls.** The 2 November work covered right-click orders,
  selecting objects under the cursor, group portraits and recorded
  selections. A direct mouse comparison with the original was still
  pending. Deployment previews and orders on unfinished structures
  needed more work.
- **Aircraft.** A transport could fly. A full bomber sortie from
  takeoff to landing remained unverified. The game still refused direct
  attack and reconnaissance orders. The roughly 7 FPS seen during 18
  concurrent builds gave no useful measure of normal play.
- **Multiplayer.** Joining by address was available. Finding games on
  the LAN, transferring maps through the game interface and continuing
  after the host left remained open. A complete session with the
  original game had yet to be verified.
- **Computer players.** The tests still needed to establish agreement
  on the choice of generals, starting decisions and what happened when
  a computer took over for a departing player.

## Visual and sound checks on 3 November

Matching camera views showed that water was missing and cloud shadows
moved differently. Dust faded after deployment, and invalid placement
previews turned red. Units ordered into a building could stop at its
edge while still reporting that they were moving. The original game's
response to that order was unconfirmed.

Night lighting, terrain detail, animation transitions, explosion timing,
contrails, voice acknowledgements and weapon loudness at different
distances still needed comparison.
