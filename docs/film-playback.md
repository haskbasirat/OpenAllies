# Original film playback results

On 11 December 2026, the Development 29 test ran all 62 original recordings. Of the 52 that opened, **11 matched every checkpoint**, 40 diverged and one ended after four ticks without a checkpoint. Nine recordings used a different game version. One file was unfinished.

The previous partial report understated two results. Southern Europe F61 already matched 294/294 and F62 matched 2,942/2,942 before the Development 29 changes. The new run advances the modded Southern Europe F37 from 41 to 60 matching checkpoints. The Market Garden F43 recording still differs at record 6,494. A diagnostic points to a possible missing random-number lookup in update 6,482. The cause is still unconfirmed.

## Combat recordings on 11 December 2026

The first two columns of results count consecutive matching checkpoints. Matching a checkpoint tests the simulation's synchronization values. Separate comparisons against sampled game state give more detail about morale, health and movement.

| Recording | Before this session | After fixes | First differing tick before → after |
|---|---:|---:|---:|
| Comrades | 234 / 951 | 335 / 951 | 3,995 → 5,712 |
| Berlin combat | 274 / 1,187 | 277 / 1,187 | 4,675 → 4,726 |
| Farmhouses | 206 / 1,818 | 250 / 1,818 | 3,519 → 4,267 |
| Kursk | 282 / 1,318 | 282 / 1,318 | 4,811 → 4,811 |

Comrades and Berlin combat are additional QA recordings. The Berlin films F05 and F18 in the 62-film table are different matches. None of the four combat recordings above is exact to the end.

The HQ deployment tests now check the original morale change from 99 to 74.25 on all four maps. The Farmhouses test verifies the removal of an unanimated object by tick 3,064. Kursk checks the construction and health updates separately. These individual state corrections can pass even when a later movement or timing error still causes the replay to drift.

Each row counts consecutive matching checkpoints before the first difference, or all checkpoints for a film that finished. For saved battles the first differing record is relative to the recording, even when the simulation clock starts later than zero. The tick column counts the recorded simulation ticks, excluding the time the engine continues running after the last order. Checkpoints compare the game's recorded synchronizer values. F54 is a reconstructed copy of an unfinished recording.

### Comparing complete battles

With the installed game one directory above this workspace, run the following from `rust-rebuild`.

```powershell
cargo run --locked -p aa-parity --example combat_trace -- .. target/combat-trace.json
```

The tool runs all four recordings through the Rust simulation. It compares all 5,274 recorded checkpoints and 13,047 sampled ticks across 89,707 simulation steps. The JSON includes per-system differences, recent orders, unresolved targets and differences shared across recordings. It keeps the original IDs and never copies recorded outcomes into the simulation. Later differences can stem from earlier ones. The checkpoint counts in the table come from a separate strict playback test that stops at the first mismatch.

On Farmhouses a local move accepted a destination on a disconnected part of the map. Checking connectivity moved the first combat difference forward by 808 ticks. On Kursk the formation's position and its leader's position differed slightly. Following the formation and correcting the simulated impact timing restored the recorded health at ticks 4,792 and 4,808.

### What still differs

| Recording | First sampled combat difference before → after | First remaining difference in the combat fields |
|---|---:|---|
| Farmhouses | 744 → 4,360 | The regiment's attack efficiency is about 0.76 in Rust and 0.79 in the recording. |
| Comrades | 600 → 6,408 | The target attack efficiency is 0.75 in Rust and 1.0 in the recording. |
| Kursk | 1 → 4,816 | Rust marks an infantry unit as under siege. The original has the flag clear. |
| Berlin combat | 688 → 4,952 | A regiment is idle while the recording shows it attacking. |

These ticks are the first *sampled combat-field* differences. The checkpoint test above covers more systems, so it can detect an earlier mismatch. A longer matching opening does not guarantee a matching battle outcome.

## Progress: November 19, 2026 → December 9, 2026 (Development 26)

| Film | Map or source | Before (Nov 19, 2026) | After (Dec 9, 2026) | Change |
|---|---|---:|---:|---:|
| F08 | Southern Europe | 3 / 16 (tick 68) | **16 / 16 (All matched)** | +206 ticks (exact) |
| F20 | (4FFA)Farmhouses | 109 / 1,818 (tick 1,870) | **206 / 1,818 (tick 3,519)** | +1,649 ticks |
| F33 | (1v1)MountianPass | 177 / 732 (tick 3,026) | **732 / 732 (All matched)** | +9,419 ticks (exact) |
| F36 | Saved battle | 1 / 3,204 (tick 19) | **11 / 3,204 (tick 235)** | +216 ticks (91/91 sampled ticks, 8/8 lanes exact) |
| F42 | Southern Europe | 156 / 630 (tick 2,669) | **245 / 630 (tick 4,182)** | +1,513 ticks |
| F43 | (2v2)Market Garden | 155 / 418 (tick 2,652) | **381 / 418 (tick 6,494)** | +3,842 ticks |
| F44 | (2v2)Kursk | 126 / 1,318 (tick 2,159) | **282 / 1,318 (tick 4,811)** | +2,652 ticks |

## Full 62-film table

| Film | Map or source | Recorded ticks | Matched / recorded checkpoints | First differing record | Result |
|---|---|---:|---:|---:|---|
| F01 | 1941 04 05 Airdrop on Crete (mod) | 43,695 | 0 / 929 | 1 | Diverged |
| F02 | Germany (mod) | 3,629 | 0 / 160 | 17 | Diverged |
| F03 | India (mod) | 3,259 | 28 / 59 | 1163 | Diverged |
| F04 | Alaska (mod) | 16,394 | 54 / 363 | 1583 | Diverged |
| F05 | (2v2)Berlin | 4,539 | 266 / 266 | — | All matched |
| F06 | Saved battle | 21,924 | 0 / 648 | 16 | Diverged |
| F07 | Alaska | 95,284 | 42 / 1995 | 1419 | Diverged |
| F08 | Southern Europe | 274 | 16 / 16 | — | All matched |
| F09 | Southern Europe (mod) | 49,041 | 0 / 1029 | 2 | Diverged |
| F10 | Southern Europe | 256 | 15 / 15 | — | All matched |
| F11 | Alaska | 2,792 | — | — | Version rejected |
| F12 | Saved battle (mod) | 151,893 | 0 / 3161 | 7 | Diverged |
| F13 | Southern Europe (mod) | 9,925 | 0 / 220 | 11 | Diverged |
| F14 | Saved battle | 93,199 | 0 / 2764 | 16 | Diverged |
| F15 | Saved battle | 74,069 | 0 / 4357 | 16 | Diverged |
| F16 | Alaska (mod) | 222 | — | — | Version rejected |
| F17 | Alaska (mod) | 1,410 | — | — | Version rejected |
| F18 | (2v2)Berlin | 13,859 | 271 / 271 | — | All matched |
| F19 | Germany (mod) | 922 | 0 / 15 | 17 | Diverged |
| F20 | (4FFA)Farmhouses | 30,920 | 250 / 1818 | 4267 | Diverged |
| F21 | Alaska (mod) | 282 | — | — | Version rejected |
| F22 | Alaska | 4,272 | 88 / 88 | — | All matched |
| F23 | Alaska (mod) | 93 | — | — | Version rejected |
| F24 | — | 0 | — | — | Unfinished file |
| F25 | Southern Europe (mod) | 22,592 | 0 / 477 | 5 | Diverged |
| F26 | Germany | 90,450 | 20 / 2636 | 625 | Diverged |
| F27 | Germany (mod) | 8,604 | 0 / 142 | 17 | Diverged |
| F28 | Southern Europe (mod) | 63,543 | 0 / 1337 | 9 | Diverged |
| F29 | Alaska (mod) | 6,585 | 50 / 166 | 1013 | Diverged |
| F30 | India (mod) | 1,300 | 22 / 34 | 737 | Diverged |
| F31 | Alaska (mod) | 10,512 | 0 / 222 | 5 | Diverged |
| F32 | Southern Europe (mod) | 4,473 | 0 / 82 | 17 | Diverged |
| F33 | (1v1)MountianPass | 12,445 | 732 / 732 | — | All matched |
| F34 | 1942 10 23 Second El Alemein Axis (mod) | 50,456 | 0 / 1072 | 14 | Diverged |
| F35 | Southern Europe | 4,710 | — | — | Version rejected |
| F36 | Saved battle | 108,795 | 11 / 3204 | 235 | Diverged |
| F37 | Southern Europe (mod) | 16,578 | 60 / 362 | 2069 | Diverged |
| F38 | (2v2)Market Garden | 259 | 15 / 15 | — | All matched |
| F39 | Southern Europe (mod) | 63,409 | 0 / 1336 | 17 | Diverged |
| F40 | Saved battle | 25,600 | 0 / 536 | 9 | Diverged |
| F41 | Southern Europe (mod) | 57,056 | 0 / 1204 | 6 | Diverged |
| F42 | Southern Europe | 10,711 | 245 / 630 | 4182 | Diverged |
| F43 | (2v2)Market Garden | 7,107 | 381 / 418 | 6494 | Diverged |
| F44 | (2v2)Kursk | 22,413 | 282 / 1318 | 4811 | Diverged |
| F45 | Alaska | 2,886 | — | — | Version rejected |
| F46 | (2v2)Berlin (mod) | 119 | 6 / 6 | — | All matched |
| F47 | Saved battle (mod) | 4 | 0 / 0 | — | No checkpoint |
| F48 | Alaska (mod) | 443 | 26 / 26 | — | All matched |
| F49 | Alaska (mod) | 11,792 | 0 / 280 | 17 | Diverged |
| F50 | Southern Europe (mod) | 3,570 | 0 / 116 | 17 | Diverged |
| F51 | Southern Europe (mod) | 46,105 | 0 / 962 | 5 | Diverged |
| F52 | Southern Europe | 190,321 | 64 / 5607 | 1871 | Diverged |
| F53 | Southern Europe | 115,752 | 86 / 3414 | 2632 | Diverged |
| F54 | Alaska | 16,058 | 41 / 341 | 1651 | Diverged |
| F55 | Southern Europe (mod) | 28,804 | 0 / 622 | 17 | Diverged |
| F56 | Alaska (mod) | 1,905 | — | — | Version rejected |
| F57 | Alaska (mod) | 28,710 | 0 / 664 | 17 | Diverged |
| F58 | Southern Europe (mod) | 2,883 | — | — | Version rejected |
| F59 | Saved battle (mod) | 20,477 | 0 / 432 | 16 | Diverged |
| F60 | India | 83,656 | 51 / 2475 | 1261 | Diverged |
| F61 | Southern Europe | 5,037 | 294 / 294 | — | All matched |
| F62 | Southern Europe | 50,028 | 2942 / 2942 | — | All matched |
