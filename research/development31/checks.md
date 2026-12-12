# Berlin and combat checks

Historical Expanded 14 control only. For current Expanded 16.1 evaluation use [the current plan](../../docs/parity-plan.md). Use a separate shell with `$env:AA_EXPANDED_VERSION = '14'` for the older recording commands below.

Run from the repository root in PowerShell with the prepared local game in its parent directory. The tests open isolated Windows profiles. The screenshots and original recordings stay local under `target`. Install Pillow in the test interpreter to include the pixel measurements.

## Compare a build

```powershell
$env:AA_GAME_ROOT = (Resolve-Path ..).Path
$game = 'release/Development-31/AxisAlliesBevy.exe'
python -B research/development31/compare_berlin.py $game --mode all --full
python -B research/development29/verify_hq.py $game
python -B research/development29/verify_lan.py $game
python -B research/development29/measure.py $game
```

The first command writes separate folders for the live recruitment, tree collision and film runs. The LAN check opens two clients on loopback. Run the last command with the other tests and compiler idle. It measures uncapped frame times during selection, purchasing, pause and resume. The timed portion excludes two seconds of initial loading. The separate button timings include the transition into the battle.

## Compare original commands and state

```powershell
cargo test --locked --offline -p aa-parity --test playback -- combat_checkpoints_before_first_difference --ignored --exact --nocapture
cargo test --locked --offline -p aa-parity --test recruit_arrival --test scenery_replay -- --include-ignored
cargo run --locked --offline -p aa-parity --example combat_trace -- .. target/combat-trace.json
```

The first test stops each replay at its first failed checkpoint. The trace command continues through later differences using the recorded orders. It reports the first sampled difference by subsystem. Matching checkpoint counts do not establish equivalent actor positions, health, timing or winners.

| Recording | Development 30 | Development 31 | First failed checkpoint tick | First differing combat sample tick |
|---|---:|---:|---:|---:|
| Berlin | 277 / 1187 | 339 / 1187 | 5780 | 5760 |
| Comrades | 335 / 951 | 395 / 951 | 6732 | 6712 |
| Farmhouses | 250 / 1818 | 286 / 1818 | 4879 | 4872 |
| Kursk | 282 / 1318 | 289 / 1318 | 4930 | 4880 |

## Review the screenshots

Pass the three paths printed by the first command, in order, to `review.py`. An optional earlier run of the same five-second capture supplies the previous build and channel differences.

```powershell
python -B research/development31/review.py $orders $trees $film --baseline $earlierOrders --combat target/combat-trace.json
```

Open `target/same-map/review.html` locally. The close view shows the five-second HQ scene. In the wide shots the left side shows the original player and the right side shows the Rust observer. The original displays a mission result over the last two frames. The newer simulation can still have surviving teammates. Recruitment and tree sequences show the Rust client under real UI input. Their frames use actual recorded tick numbers, which can differ slightly from the requested times.
