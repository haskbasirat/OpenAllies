# How OpenAllies is compared with the latest supplied game

The current reference is **Axis & Allies Expanded 16.1**, game **1.0.5.16**.
The local stable release feed, installed manifest, executable and version overlay
identify the reference. The Development number identifies a Rust build. Neither
the version of a Rust build nor the newest screenshot determines the original
game version. Older baselines, including expanded 14, are historical controls.

## What earns a match

Rate each required case and each dimension independently. The labels are
ordinal, with no weighted average. A critical difference stays visible even
when the rest of a frame or a film agrees.

| Rating | Evidence |
|---|---|
| Unverified | Reference or candidate missing, untrusted version, different camera or game state, uncontrolled input, or missing measurement |
| 0 · Different | A rule, outcome, command, visual feature or required limit differs, or the case crashes or hangs |
| 1 · Partial | Some measured steps agree. A known deviation or gap in the sequence remains |
| 2 · Measured | All automated checks for that case pass. Independent visual, motion or listening review is still pending where relevant |
| 3 · Verified | Repeatable end-to-end match on the target version, with the required measurements and direct inspection of every relevant part |

Report counts in each bucket and a list of open cases. A passing check with
missing evidence cannot raise its parent to verified. No global percentage
or completion claim until every case in the inventory is verified. New maps,
controls, content and regressions extend that inventory. Preserve previous
results with their build identity.

## Comparison order

1. Verify each manifest file by length and SHA-256, the executable, loose data,
   language, installed version and selected mod. Index maps, nations, generals,
   campaigns, interface pages, hotkeys, unit types, animations and effects from
   that installation. Record the build hash and the settings of each run.
2. Drive both clients with the same scenario, seed, seats and recorded commands.
   Record the real tick, camera, selected units, player or observer role, fog,
   skin, scale, speed and resolution. Refuse a visual pass when these differ.
   A successful Rust-only test is useful for regressions but cannot establish
   an original-game match. Keep private profiles and original assets local.
3. Compare unmodified replays to the end. Find the first changed state per
   subsystem, the first different checkpoint and the eventual winner independently.
   Capture a short window around each first mismatch and compare events, random
   draws and their order. Never inject reference state into a scored replay.
4. Review the first frame, transition and settled frame of each action side
   by side, at actual size, in a wipe view and as a sequence at native speed.
   Inspect the worst local regions along with every small required feature.
   Repeat the same scene to tell normal variation in animations from a reproducible difference in OpenAllies.
5. Fix the first supported cause. Retest the small case, the full recording,
   other maps and the broader inventory. Reject a change that hides an input,
   skips a command, trades one verified match for another or introduces a crash.
   Recheck a clean start, reload and second run of the actual candidate binary.

## Independent acceptance criteria

The numeric visual limits below are proposed regression alarms. They can
reject an image. Passing them alone cannot certify an image. Compare the
same pixels without scaling or warping. Record any excluded region and its
reason. Check excluded UI or effects separately.

| Dimension | Required evidence |
|---|---|
| Installation and rules | Verified current inputs. Check all five nations, original and added HQ badges through 40, transitions at 20/21 and USA 28/29, refusal at 41, 200 regiment slots earned through HQs, 100 building limit and 16 sides. Test below, at and above each limit. |
| Screens and input | Main, options, hotkeys, multiplayer, staging, campaigns, editor, loading, battle, pause, scoring and result screens. Compare text, font, baseline, bounds, enabled states, cursor and action on hover, click, cancel and reopen. Static edges within one pixel, no clipping, missing labels or wrong hit targets. Include 1280×720, 1920×1080 and the user's active display settings. |
| World and lighting | Compare terrain, texture seams, water, fog, silhouettes, ground contact, shadows, overlays, minimap, badges, smoke, lamps, fire, debris and tracks separately. Flag regional mean absolute channel error over 3/255, over 1% of pixels with any channel off by more than 20, or a 32×32 tile mean over 8/255. Small missing objects fail even below those limits. Require repeated native variation measurements and direct review. |
| Motion and timing | Match spawn position, exit door, heading, speed, formation center and each member, turns, arrival, idle, stance and clip phases. Compare deployment, construction, damage, death, tree fall, bounce, sinking, removal, regrowth and cancellation. Simulation events must agree at the recorded tick. Rendering must present each event within one native frame, with no missing or extra stages. |
| Battle and outcomes | Every comparable checkpoint, command, random draw, actor state and event agrees. Compare economy, supply, research, fog, sight, movement, targeting, damage, morale, routing, reinforcements, air, transport, special operations, AI decisions, objectives, winner and end time. Check sampled state even when a checkpoint passes. |
| Content and persistence | Cover every shipped map and generator, scenario scripts, campaign and strategic branches, editor, save/load, original films and new recordings. Compare resumed state and subsequent commands, compatibility errors, results and return to menu. List any unsupported cases. |
| Multiplayer | Verify each seat's controls, chat bounds, readiness, transfer, side selection, launch, command delivery, shared checksums through results, failures and reconnect behavior where supported. Exercise LAN, direct and online workflows separately. Keep online cases unverified without an authorized live test. |
| Audio and video | Compare selected event, language, mix, timing, attenuation, looping, stop, visibility, music, cutscene playback and subtitles using matched output. Verify by listening and watching. |
| Stability and responsiveness | No freeze, deadlock, dropped input, crash or desync. Compare first and repeated clicks, load, large battles and long sessions. Record median, 95th, 99th and worst frame time, click latency, CPU and GPU settings. Track the separate 600 FPS request with uncapped measurements at reported resolution. |

Use Berlin as the repeatable control. Run the latest supplied game recordings
and their screenshots first for current-version action evidence. Keep older
Berlin, Comrades, Farmhouses, Kursk and the historical recording collection
as separate regression tests. Add a current reference for each old case
before using its result to certify the new target.
