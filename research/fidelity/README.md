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

Each checkpoint covers the records before its own record. Compare its
expected entry count and hash with the local boundary, and inspect the
local hash at the expected index separately when the counts differ. The
residual counts entries after subtracting clocks and command markers.
The per-site breakdown comes from the Rust simulation. The recording
does not identify the original call sites. A matching count or hash
alone cannot establish that the same decisions occurred.

## Compare the simulation with a local original playback

The original ran each film to the end on a private desktop with a separate
profile. The game and rule files were checked against Expanded 16.1. The
local sampler recorded world updates and random draws. Keep the recordings,
raw sample files, game logs and personal settings out of version control.
After a new capture, preserve its film pair before a skirmish rotates it.
Store the original pair in the capture folder's `hold` directory if necessary.

```powershell
$local = 'target/fidelity/native-36'
python -B research/fidelity/native.py $local 0 "$local/full0.log" "$local/full0.txt"
python -B research/fidelity/native.py $local 1 "$local/full1.log" "$local/full1.txt"
$receipts = 'full0', 'full1'
foreach ($i in 0,1) {
    cargo run --locked --offline -p aa-parity -- trace "$films/LastFilm_$i.RFM" --compare-native "$local/$($receipts[$i]).json" --out "target/fidelity/paired-$i.jsonl"
}
python -B research/fidelity/report.py $client $views $short --comparisons target/fidelity/paired-0.comparison.json target/fidelity/paired-1.comparison.json
```

The comparison checks the recording, text table, seed, release, and
sample hash before playback. It observes real simulation updates without
feeding recorded values into the world. Include the last record even
when it has no commands. A sample at update N closes the window through record
N−1. A sparse trace can help find an error, but the viewer requires every
update. Caller classification relies on a stack scan and is reported
separately from numeric draw order. A matching draw sequence alone can
miss two actors exchanging actions. Use the per-object fields to check it.

## Longer follow-up recording

The longer Southern Europe recording shipped in the local Expanded 16
profile. It has 15,353 updates. Play it through the verified **16.1**
executable in a separate profile with its own film and text table. Keep the
two 16.1 recordings intact. Do not substitute an older executable or treat
the old game's log as proof of how 16.1 plays it.

With the completed, isolated playback and its matching sampler output
already under `target/fidelity/native-40`, run the following in PowerShell.

```powershell
$local = 'target/fidelity/native-40'
$inputFilm = "$local/game/Profile/data/Films/LastFilm_1.RFM"
python -B research/fidelity/native.py $local 1 "$local/full2.log" "$local/full2.txt" --extended
cargo run --locked --offline -p aa-parity -- trace $inputFilm --compare-native "$local/full2.json" --out target/fidelity/extended.jsonl
python -B research/fidelity/capture.py $client --extended
```

The extended check pins its own input hashes, seed and tick count. It also
requires the 16.1 data, a clean end-of-film log and a complete trace. Report
its result separately. With a client that logs its consumed record count,
add `--extended $extraView target/fidelity/extended.comparison.json` to
the report command alongside the two primary comparisons. Use the folder
printed by the last command as `$extraView`.

## Compare recorded events

The two current game logs provide additional observations of the matches.
Keep their original files local. Use a new output name for each trace and
report, then run both films to completion.

```powershell
foreach ($i in 0,1) {
    cargo run --locked --offline -p aa-parity -- trace "$films/LastFilm_$i.RFM" --out "target/fidelity/trace-$i.jsonl"
}
python -B research/fidelity/events.py target/fidelity/trace-0.jsonl target/fidelity/trace-1.jsonl --out target/fidelity/events.json
```

For the separate longer recording, add
`--extended target/fidelity/extended.jsonl target/fidelity/native-40/full2.json`
to the events command and use a new output name. Keep the native log, text
trace and receipt together with the same base name. This adds a third result
without changing the two primary counts. Report the common prefix and the
extra and missing events even when only an individual category differs.
To include the event table in the local viewer, pass the resulting file to
`report.py --events` along with the corresponding comparisons. Keep each
`.jsonl` trace adjacent to its `.comparison.json` file so the viewer can
check its digest and reject results from a different run.

The reader checks the original log and recording hashes, edition, seed,
record sequence and checkpoint totals. It checks all three map analyses
for agreement on navigation rectangles, regions and islands. It compares
ownership transfers, truck conversions, member reattachments and responses
to attacks from outside the unit's operating range. Reattachments use the
one decimal place printed by the native log. The reporter lists the exact
common prefix, then the longest ordered set of one-to-one matches and any
unpaired events on either side. A zero count on both sides gives no
coverage for that event type. Original log line numbers are not timestamps.
An ordered match provides no guarantee that the simulation ticks agree.

If the sampler stays attached into the first update after the last film
record, the trace command checks the observed post-film prefix separately.
Only the draws through the final recorded update count toward the battle.
The viewer rejects an incorrect post-film value, caller, update number or
unaccounted draw. The extra update never changes the replay summary.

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
