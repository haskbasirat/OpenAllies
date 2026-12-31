# Current game comparison

The local reference is Expanded 16.1, game 1.0.5.16. The installation,
recordings and reference images stay on this computer. Read
[the acceptance criteria](../../docs/parity-plan.md) before interpreting
any result. The harness measures progress, including differences.

## Reproduce

Run in PowerShell at the repository root with Python 3, Pillow and NumPy.
Use an uncopied pair of recordings with the signatures in `reference.py`.
Original LastFilm files can rotate. A different recording or release needs
its own capture list, version check and evidence for the camera positions.
The audit stops if those files change. It reports changes to the two mutable
settings files separately from game assets.

```powershell
$env:AA_GAME_ROOT = (Resolve-Path ..).Path
$env:AA_EXPANDED_VERSION = '16.1'
$client = 'release/Development-40/AxisAlliesBevy.exe'
python -B research/fidelity/reference.py
python -B research/fidelity/capture.py $client --player
python -B research/fidelity/capture.py $client --film 1
```

The commands each print a fresh output directory under `target/fidelity`.
Use the two capture paths as `$views` and `$short`, respectively.

```powershell
python -B research/fidelity/report.py $client $views $short
python -B -m unittest discover -s research/fidelity
```

Open `target/fidelity/scorecard.html` next to `scorecard.json`. Keep the
capture directories in place. The local report links to screenshots and
logs that can contain personal details. Do not publish them.

For a permanent comparison add `--name development-40` to the report
command. The HTML links to the matching JSON file. A new named report
cannot replace an existing pair. Use a fresh name on later runs.

## What the captures establish

The first film contains a Southern Europe match. Replays retain the original
commands and checksum checks. The QA player camera uses the actual German
HUD and simulates local selection. Normal replay viewing uses the observer
controls. Fast playback between captures advances the test clock. It resets
before the scene. The original screenshots contain event context, camera
landmarks and resource values, but no exact world tick. The Rust samples are
measured on the listed ticks. These are event-aligned comparisons. Neither the
pixels nor the simulation are snapped to the original. An unavailable selection,
incorrect outcome or mismatched checkpoint remains open.

The second recording is an independent command and synchronization test.
The menu harness pairs seven screens from the current release at 1600×900.
Use `python -B research/fidelity/menus.py --exe $client --window 1600x900`
and inspect the printed folder's `frames.json`. Background movies, profile
names, notifications, and an active cursor can change across runs. Check
control positions, text widths, selection and behavior independently. The
three older 1024×768 captures come from 16.0 and stay separate.
Pass `--menus $menuFolder` to `report.py` to add those seven comparisons
to the viewer. The report checks the client hash, the original screenshots,
the reference playback log and the measurements for each menu region.

## Finding a replay difference

Use the same installation and normal version checks for the batch reader,
the headless trace and the interactive game. Keep a separate output folder
for each edition. The reader retains older recordings in that folder when
the game rotates its LastFilm files.

```powershell
$films = Join-Path $env:AA_GAME_ROOT 'reconstruction/release/Expanded-v16.1/game/Profile/data/Films'
cargo run --locked --offline -p aa-parity -- corpus --out target/fidelity/current-census --films "installed=$films"
cargo run --locked --offline -p aa-parity -- trace "$films/LastFilm_0.RFM" --from 2510 --until 3080 --watch 31,45,66,75,76,77,2404,2574,2575,2585,2588 --out target/fidelity/first-contact.jsonl
```

Check `target_check` in the census. A film may decode on the current
registry despite failing the game's version or build check. A different
target cannot reuse the same census folder.

Choose a fresh JSONL file for each trace. Playback starts at record zero.
The range only controls detailed output, with an inclusive start and
exclusive end. Use full decimal game IDs, including generation bits, for
the watched units. The observer reads simulation state before the player
discards each tick's log. It cannot edit the recording or the world.

Each checkpoint covers the orders that came before it. If two runs disagree,
compare the number of entries and the checksum at the same point in each run.
A matching count or checksum alone cannot establish that both players made
the same decisions.

## Compare a complete battle

Use the same recording, edition, settings and seed in both runs. Keep the original files, any recordings and personal settings local. The comparison set includes two short battles and a longer recording spanning 15,353 updates.

Report the first differing order or event and the number of consecutive matching checkpoints. If the recording ends, distinguish a verified end from a test that stopped early. A missing sample cannot count as a match.

Compare event order and timing separately. A matching event sequence can still occur at different times. When an event never occurs in either run, mark it untested. Only updates covered by the recording belong in the replay score.

## Additional tests

Use the current release for the following commands. The default Rust
selector reads `reconstruction/release/Expanded-v16.1/game` and the
associated checked Data overlay. The explicit environment setting
`AA_EXPANDED_VERSION=14` is for older tests in a separate shell only.

```powershell
cargo test --offline --locked -p aa-rules --lib runtime::tests -- --include-ignored
cargo test --offline --locked -p aa-play --test expanded_limits -- --include-ignored
cargo test --offline --locked -p aa-parity --test runtime_films -- --include-ignored --nocapture
python -B research/development29/verify_hq.py $client
python -B research/development29/verify_lan.py $client
python -B research/development29/measure.py $client
```

Run performance measurement alone. It uses 1600×900 with VSync off and
reports frame times after the first two seconds, plus the individual button
timings including the transition into battle. The LAN run uses two profiles
on the same computer and has no online component.
