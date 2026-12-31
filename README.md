<p align="center">
  <img src="docs/assets/openallies-banner.svg" alt="OpenAllies: a remake of the Axis &amp; Allies (2004) RTS" width="100%">
</p>

<p align="center">
  <img alt="Language: Rust" src="https://img.shields.io/badge/language-Rust-b7410e?logo=rust&logoColor=white">
  <img alt="Edition 2024" src="https://img.shields.io/badge/edition-2024-6e5523">
  <img alt="Engine: Bevy 0.20.1" src="https://img.shields.io/badge/engine-Bevy%200.20.1-232326">
  <a href="#download-development-48"><img alt="Download for Windows, macOS and Linux on x64 and ARM64" src="https://img.shields.io/badge/platforms-Windows%20%C2%B7%20macOS%20%C2%B7%20Linux-2f6f9f"></a>
  <a href="LICENSE"><img alt="License: MPL-2.0" src="https://img.shields.io/badge/license-MPL--2.0-3b7f2f"></a>
  <img alt="Status: playable test build" src="https://img.shields.io/badge/status-playable%20test%20build-c77d00">
</p>

**OpenAllies** recreates **Axis & Allies (2004)**, the real-time strategy game by TimeGate Studios, in Rust with the [Bevy](https://bevyengine.org/) engine.

**You’ll need your own copy of Axis & Allies (2004).** Select the folder containing `Data.rwd` in the launcher. OpenAllies reads the maps, models, artwork, animations, sounds and rules from that folder. The download doesn’t include the original game’s data archives.

> [!IMPORTANT]
> OpenAllies is a **work in progress**. You can play custom battles, campaign missions and the World War II strategic game, record films and watch original recordings. Long recordings can still diverge during playback. See [Project status](#project-status) and [Matching the original](#matching-the-original).

## Download Development 48

Choose your operating system and processor below. You need your own **Axis & Allies (2004)** game files. The original game folder is enough.

| System | x64 | ARM64 | Start the launcher |
|---|---|---|---|
| **Windows** | [Intel or AMD ZIP](https://github.com/haskbasirat/OpenAllies/releases/download/development-48/OpenAllies-Development-48-windows-x64.zip) | [Windows on ARM ZIP](https://github.com/haskbasirat/OpenAllies/releases/download/development-48/OpenAllies-Development-48-windows-arm64.zip) | `Start.cmd` |
| **macOS** | [Intel Mac ZIP](https://github.com/haskbasirat/OpenAllies/releases/download/development-48/OpenAllies-Development-48-macos-x64.zip) | [Apple silicon ZIP](https://github.com/haskbasirat/OpenAllies/releases/download/development-48/OpenAllies-Development-48-macos-arm64.zip) | `Start.command` |
| **Linux** | [Intel or AMD ZIP](https://github.com/haskbasirat/OpenAllies/releases/download/development-48/OpenAllies-Development-48-linux-x64.zip) | [Linux ARM64 ZIP](https://github.com/haskbasirat/OpenAllies/releases/download/development-48/OpenAllies-Development-48-linux-arm64.zip) | `./start.sh` |

1. Extract the **entire ZIP** into a writable folder. Open the launcher using the script above or run `OpenAllies.exe` on Windows.
2. Select the original game folder containing `Data.rwd`. Keep the music, speech, video and skin archives with it. On macOS or Linux, you can copy the folder over without running the Windows game.
3. Choose **Start setup** and then **Play**. If you have an earlier version, use **Updates** in the launcher to install the new version.

[Release notes and SHA-256 checksums](https://github.com/haskbasirat/OpenAllies/releases/tag/development-48) · [Platform requirements](docs/releases.md#packages) · [Privacy](https://playopenallies.com/privacy)

### Play together

Use Development 48 on every computer. Select **Multiplayer → Internet**, read the online terms and choose **Yes** to continue. Epic Online Services signs you in automatically with a device ID. One player creates a game. The others select it in the list and choose **Join**. The ZIP includes the online components. You don’t need an Epic account or the Epic Games Launcher. **LAN** and **Join Direct** work even if you decline the online terms.

**Development 47 multiplayer checks.** A host, two guests and an AI played on a single Windows PC. We dropped 174 packets, and both guests matched the host for all 2,088 shared ticks. All 129 scripted orders were accepted. The Windows x64 and Linux x64 downloads took turns hosting a locked Internet room on one PC. Both rejected a wrong password and accepted the corrected one. Both games stayed in sync for all 342 shared ticks with Windows hosting and 343 with Linux hosting. Full matches on separate computers still need testing.

### What’s new in Development 48

[Watch the anti-aircraft gun on Crete in slow motion](https://playopenallies.com/openallies#development-48). The barrels follow the aircraft and the muzzle flashes stay at the tips as the gun turns.

- **Steadier turrets.** Guns hold their aim between shots and account for the slope under the vehicle. Separate guns can track air and ground targets at the same time. Damage and firing rates are unchanged.
- **Clearer troop selection.** In Modern, a mint outline with a dark rim scales with screen resolution. The light fill keeps troops visible. Legacy keeps its translucent blue box.
- **Clearer views at a distance.** Modern graphics no longer add distance haze or an extra moving layer of cloud shadows. The **Volumetric Atmosphere** switch has been removed from both settings menus. Older settings files still load. Night lighting, water reflections and fog of war remain.

| Modern selection in Development 47 | Modern selection in Development 48 |
| --- | --- |
| ![Selecting troops on grass at Market Garden](https://playopenallies.com/assets/dev48/grass-47.webp) | ![The same selection with a mint outline and dark rim](https://playopenallies.com/assets/dev48/grass-48.webp) |

[Compare grass, snow, night and Legacy](https://playopenallies.com/openallies#selection-48) · [Development 48 changelog](https://playopenallies.com/history#dev-48) · [Windows test results](docs/development48-results.md)

### Development 47 highlights

| Development 46 | Development 47 |
| --- | --- |
| ![Market Garden river in Development 46](docs/screenshots/river-46.webp) | ![Water and field textures in Development 47](docs/screenshots/river-47.webp) |

[Drag the divider to compare four scenes](https://playopenallies.com/history#dev-47) · [Read the release notes](research/development47/changes.txt) · [See the test results](docs/development47-results.md)

- **Modern graphics.** Light picks out terrain and water. Flames and smoke follow projectiles, wrecks stop flickering under fog, and long battles skip unused animation poses.
- **Unit flags and movement.** Engineers, anti-aircraft units and mobile guns have distinct symbols. Quick right-clicks register reliably. Multiplayer recordings preserve the direction of a move.
- **Multiplayer.** Guests joining at once get separate seats. LAN joins can retry immediately. Password prompts, pause and speed controls, packet recovery and disconnect timing have been fixed.
- **AI.** Trucks can retry construction. Commanders check other labs for research and validate special ability targets before sending follow-up forces.
- **Launcher updates.** Each update uses a separate backup so files locked by an earlier installation no longer block the next one.

## Screenshots

| | |
|:---:|:---:|
| ![The main menu opens Multiplayer and Single player over the menu film](docs/screenshots/main-menu.gif) | ![US infantry and tanks attack German positions in a meadow](docs/screenshots/battle.gif) |
| The main menu | US infantry and tanks attack in the Modern interface |
| ![One battle, with a line sweeping between the Legacy and Modern looks](docs/screenshots/modern-legacy.gif) | ![Transport planes drop paratroopers over Crete at night](docs/screenshots/campaign.gif) |
| The same battle in Legacy and Modern | Campaign: paratroopers drop over Crete |
| ![Headquarters trucks unpack into buildings next to a Corps HQ](docs/screenshots/banners.gif) | ![Choosing between the tutorial, Allies and Axis missions](docs/screenshots/campaign-pages.gif) |
| Division trucks unpack beside the Corps HQ | Choosing a campaign mission |
| ![The score screen with line charts for four commanders](docs/screenshots/scoring.gif) | ![Choosing the Fall of Berlin map and two commanders](docs/screenshots/custom-setup.gif) |
| Scores of four commanders after a battle | Setting up a custom battle |
| ![Painting land and raising a ridge in the scenario editor](docs/screenshots/editor.gif) | ![The World War II map of Europe, Asia and Africa with armies](docs/screenshots/ww2-map.gif) |
| Painting and raising land in the scenario editor | The World War II map |

The launcher:

![The OpenAllies launcher with the Play button](docs/screenshots/launcher.jpg)

---

## Contents

- [Download Development 48](#download-development-48)
- [Goals](#goals)
- [How we check gameplay](#how-we-check-gameplay)
- [Project status](#project-status)
- [Matching the original](#matching-the-original)
- [Architecture](#architecture)
- [Building and running](#building-and-running)
- [Repository layout](#repository-layout)
- [Contributing](#contributing)
- [License](#license)
- [Legal](#legal)

## Goals

| | |
|---|---|
| **Gameplay** | Keep combat, movement, AI and the economy consistent with the original game. |
| **Two interfaces** | Choose the original menu and HUD layouts in Legacy or the updated controls in Modern. |
| **Desktop platforms** | [Test builds](#download-development-48) for Windows, macOS and Linux on x64 and ARM64. |
| **Performance** | In earlier tests, 150 regiments took about 5 ms per simulation tick and 2,000 moving soldiers took 23 to 45 ms. The game allows 62.5 ms per tick. |
| **Scale** | Let larger battles use available memory while respecting the unit limits in the selected rules. |

## How we check gameplay

We play a recorded battle in OpenAllies and compare the state of the game at each checkpoint with the original recording. The first mismatch tells us where to look for differences in movement, targeting or combat. A complete match only covers the orders and conditions in that recording.

We also compare screenshots, unit speeds, damage, recruitment times and AI decisions. [See the results and known differences](#matching-the-original).

## Project status

We use **Expanded 16.1** (game **1.0.5.16**) for comparison tests. Players can use an original 2004 game folder.
See the [comparison plan and rating criteria](docs/parity-plan.md) and
[local capture instructions](research/fidelity/README.md). Older recording tables below describe earlier versions. Expanded
14 recordings are historical regression cases.

**Development 48 Windows checks.** All 515 desktop game tests and two separate Legacy options tests passed. We also checked troop selection in both interfaces on grass, snow and a night map. [See the checks and their scope](docs/development48-results.md). The multiplayer, AI and replay figures below are from Development 47.

✅ Working · 🚧 In progress

| Area | Status | Notes |
|---|:---:|---|
| Multiplayer | ✅ | Host or join a LAN game, use Join Direct or browse Internet lobbies. Two guests stayed in sync with the host for 2,088 ticks despite 174 dropped packets on one Windows PC. |
| OpenAllies saves | ✅ | Save a single-player custom battle and resume it from the menu using an .oab file. |
| Film playback | ✅ | Watch a recording from any side and change playback speed. The six Development 47 recordings matched all 591 checkpoints. |
| Scenario editor | ✅ | Edit terrain, water, units, starting positions, triggers and named areas in existing scenarios. Undo changes and save the map as an .RMP file. |
| World War II strategic map | ✅ | Buy armies, fight battles, return to the strategic map and save your campaign. |
| Combat and morale | ✅ | Units take damage, gain experience, entrench and retreat. The Kursk heavy-combat replay matched all 197 checkpoints. |
| Regiment movement | ✅ | Move formations, queue waypoints and drag to set the direction units face on arrival. |
| AI skirmishes | ✅ | Play against computer commanders that recruit, build bases, research technology and attack. |
| Campaign progression | ✅ | Select missions, retry battles and unlock the next mission after a victory. All 26 mission maps load. |
| Original menus, setup and loading screens | ✅ | Main menu with the original video, Single Player, the Custom staging screen, Random Map and scenario dialogs. The Modern interface has its own page for each. |
| Random map generator | ✅ | Exact on the standard data: all 12 maps compared equal the original's world. Mods with their own random map folder are not exact yet. |
| Original maps | ✅ | All 80 original maps load. |
| In-game HUD | ✅ | Economy bar, unit panel, 3D portraits, action buttons, minimap with city flags, message log, game menu, tooltips, formation tips and control groups, in the Legacy and Modern interfaces. |
| Camera, selection, orders | ✅ | Click, box and double-click selection; move, attack, bombard, guard, retreat, explore, rally points, context cursors and group orders. |
| Economy, recruiting, research, supply | ✅ | Income and upkeep, recruit queues, truck deployment, supply zones, city capture and captured-city team colours. |
| Fog of war | ✅ | The original's zones on every building, regiment and city, on the map and the minimap, gating world effects and audio. |
| Unit banners and selection marks | ✅ | Original banner models and decals, health/morale/supply bars, footprint selection outlines, opaque unpack previews, move/follow/rally flags and attack waypoints. |
| Rendering | ✅ | Bevy 0.20.1 draws the original models, animations, terrain, tracks and shadows. |
| Effects | ✅ | Building ground patches, waving flags, weapon/tracer/flamethrower/rocket effects, contrails, night lighting, enchantment glows, construction and weather. |
| Sound and music | ✅ | Battle sounds with Fog-of-War gating, unit and general voices, building sounds, menu music, win/loss music and live volume preview. |
| Films: recording | ✅ | Battles record films in the original's format, and the original game can open them. |
| Individual routes and collisions | 🚧 | Lone units still take simpler routes. Collisions can change where they end up. |
| AI decisions and timing | 🚧 | With the starting seeds alone, the AI matched 19 of 76 orders exactly. Research choices and deployment timing still differ. |
| Original film accuracy | 🚧 | Three Berlin recordings still diverge. The other 13 compatible films in the wider 16.1 test matched throughout. |
| Campaign completion checks | 🚧 | Automated play has won 10 of 26 missions. The other 16 still need a complete playthrough. |
| Original .RSG battle saves | 🚧 | Three tests failed when reopening a rewritten save. Import and export remain unavailable. |
| Cross-platform testing | 🚧 | Gameplay on ARM64 and macOS still needs testing, as do full Internet matches between computers. |

Each system lists the behaviours still to be compared with the original game; dated progress notes live in [`HANDOFF.txt`](HANDOFF.txt) and [`docs/`](docs/).

## Matching the original

An original film records orders and periodic synchronization checkpoints. OpenAllies replays the orders and compares its computed checkpoint values with the recording. A difference identifies the first checkpoint where the simulation has drifted. Separate traces compare details such as unit positions, health and supply.

### Development 47

| Test | Matched |
|---|---|
| Four v14 battles | **5,274 / 5,274** checkpoints across Berlin, Comrades, Farmhouses and Kursk |
| Kursk heavy combat, 16.1 | **197 / 197** checkpoints through tick 13,280 |
| Wider 16.1 film test | **2,863 / 3,366** checkpoints. Thirteen of 16 compatible films matched throughout. Three Berlin recordings diverged. |
| Six newly recorded films | **591 / 591** checkpoints |
| Independent AI decisions | **19 / 76** exact orders from the seeds alone. With extra timing information during testing, **61 / 76** matched. |

[What the tests measure](docs/development47-results.md)

### Earlier recording tests

The 11 December 2026 sweep covered 62 recordings, including eight that start from saved battles. The accuracy check stops at the first differing checkpoint or runs through the last recorded tick. [See the result for each film.](docs/film-playback.md)

| Test | Result |
|---|---|
| A 2-against-2 Berlin film, matching checkpoints in order | **266 of 266**: all recorded checkpoints match, up from 32 at the start of November and 140 in Development 24. This film has almost no fighting |
| Real recorded films that open | **52 of 62**. The other 10 refuse with the original's own messages (9 made by another version of the game, 1 never finished) |
| Original recordings matching every checkpoint to the end | **11 of 62**, including `(1v1)MountianPass` (732 of 732 over 12,445 ticks) and a Southern Europe random-map recording (16 of 16, all 274 sampled ticks across all eight simulation lanes). Another recording ended after four ticks with no checkpoint to compare. Of the 52 that opened, 40 diverged at a recorded checkpoint |
| A longer Berlin game played by a person | **271 of 271** over the full 13,859-tick recording |
| Saved-battle replay | One saved-battle recording matches all **91 of 91** sampled ticks across all eight simulation lanes (combat, economy, existence, fog, movement, production, random stream and supply), and a late-game saved battle matches with zero differences in supply and production |
| Films recorded by OpenAllies, replayed in OpenAllies | **Every checkpoint**: 204 of 204 and 240 of 240 in the runs checked, with real fighting |
| Random map generator | **12 of 12** maps compared equal the original's world: every object, both height layers, tiles and the final random state |
| Films we record, opened in the original | The original opens them. A Berlin game between computers, recorded by OpenAllies, plays in the original with every checkpoint in sync: 117 of 117 in the latest run |
| Four original combat recordings | Comrades now matches **all 951 checkpoints**, up from 421 in Development 42. Berlin combat matches 509 of 1,187, Farmhouses 317 of 1,818 and Kursk 661 of 1,318, and then they go out of step. |

Comrades is a two-against-two battle. See [earlier combat comparisons](docs/film-playback.md#combat-recordings-on-11-december-2026).

### Progress over time

#### Milestones by date

| Date | Build | Key parity milestones |
|---|---|---|
| 1 Nov 2026 | Pre-Dev 24 | Berlin 2v2 film: `32 / 266` checkpoints |
| 5 Nov 2026 | Development 24 | Berlin 2v2 film: `140 / 266`; LAN and EOS online multiplayer playable |
| 15 Nov 2026 | Development 25 | Berlin 2v2 film: **`266 / 266`** (100% exact); longer human Berlin: `94 / 271` (3,380 ticks); at least `6` original films matching to end |
| 19 Nov 2026 | Post-Dev 25 sweep | **`7 / 62`** original films matching to end; longer human Berlin: **`271 / 271`** (13,859 ticks); custom map transfer and campaign checks added |
| 9 Dec 2026 | Development 26 | **`9 / 62`** original films matching to end (`(1v1)MountianPass` **`732 / 732`** and Southern Europe `F08` **`16 / 16`**); saved battle `F36` **`91 / 91`** sampled ticks across all 8 lanes (`0` diffs); major advances across all combat films |
| 9 Dec 2026 | Development 27 | **Rendering & FPS optimization** (~1,976 terrain PSOs → <10, ~8,500 doodads → ~250 chunks, 32×32 terrain chunks, tuned shadows & UI/fog hot paths); **in-game selection & order feedback parity** (animated enemy `attack`/`bombard`/`repair` cursors, red `ViewFlash` target confirmation, team-colored move & 3D building rally point flags); **audio/VFX & original UI polish** (Berlin 2v2 unchanged at `266 / 266`) |
| 9 Dec 2026 | Development 28 | **Exact native selection, hover, placement & waypoint parity**: full footprint-sized building `FocusedSquare` and unit `FocusedCircle` ground decals, removed `SelectedSquare` on selected buildings and green corners on selected banners, restored `FocusedCircle` on hovered trucks/units, fixed box selection to ignore buildings and deployed HQs when troops are inside the box, made unpack previews solid opaque, added 3D waving follow flags (`WaypointMoveActor.nif`) and 3D crossed rifles (`WaypointAttackActor.nif`) above target banners, fixed attack cursor & red target flash on enemy regiments; Berlin 2v2 unchanged at `266 / 266` |
| 12 Dec 2026 | Development 38–41 | **Expanded 16.1 (`1.0.5.16`) target**: matched all three Expanded 16.1 battle traces (`LastFilm_0` 134/134, `LastFilm_1` 57/57, extended 15,353 ticks) with 100% matching random draws; terrain pool, ground shadows, breakable trees, audio manager, group movement, HUD/minimap/zone borders, and stock film compatibility |
| 15 Dec 2026 | Development 42 | **Combat parity, Expanded 16.1 visual/menu/FPS fidelity & Scenario Editor sculpting**: weapon enchantments/paralyze stun, group wakeups, airborne transport HQ attachments, heal stance refresh (`Comrades` `395 → 421 / 951`, `Berlin combat` `356 → 363 / 1,187`); non-sRGB textures, snow-free 3D portraits, blue captured-city flags, `-99.2%` scenario menu diff, `253.5 → 265–278 FPS` (`-50%` frame spikes); full Scenario Editor height sculpting, water editing & actor/prop tools with unified Undo/Redo |
| 19 Dec 2026 | Development 43 | First downloads for Windows, macOS and Linux on x64 and ARM64; new launcher with signed updates; trigger and named-area editing |
| 20 Dec 2026 | Development 44 | Setup from the original 2004 game folder; player profile; Internet games with an automatic device ID, checked between Windows and Linux on one PC |
| 25 Dec 2026 | Development 45 | Modern interface, camera and graphics beside Legacy; all three Expanded 16.1 recordings still match every checkpoint (`134 / 134`, `57 / 57`, `249 / 249`) and every random draw; automated play wins `10 / 26` campaign missions |
| 27 Dec 2026 | Development 46 | New Modern interface in the original's battle layout with its own icons, city names and flags; new launcher in the same style; the recorded Comrades battle now matches the original to its end (`951 / 951` checkpoints), and all three Expanded 16.1 recordings still match (`134 / 134`, `57 / 57`, `249 / 249`) |
| 30 Dec 2026 | Development 47 | Four historical battles and the separate Kursk heavy-combat test matched throughout. Simultaneous joins, move orders, AI construction and research, and update recovery improved. |
| 30 Dec 2026 | Development 48 | Turrets hold their aim and muzzle flashes follow the barrels. Modern selection is easier to see on light and dark ground. Modern graphics drop the extra haze and moving cloud shadows. |

#### Before and after: Development 41 → Development 42 (15 December 2026)

| Area | Before (Dev 41, 12 Dec 2026) | After (Dev 42, 15 Dec 2026) |
|---|---|---|
| Combat replay parity (`Comrades` & `Berlin combat`) | `Comrades`: `395 / 951` (tick `6,732`); `Berlin combat`: `356 / 1,187` (tick `6,069`) | **`Comrades`: `421 / 951`** (tick `7,174`, **`+442` ticks**); **`Berlin combat`: `363 / 1,187`** (tick `6,188`, **`+119` ticks**, production **`+12,152` ticks**); all 3 Expanded 16.1 traces & Berlin 2v2 (`266/266`) remain exact |
| 3D selection portraits & captured cities | Mediterranean soldier portraits showed a milky white winter snow overlay (Agrinion Selection MAE `7.71`, worst `82.13`); vehicle portraits missed team trim; captured Agrinion town hall flag stayed white | Biome-aware portrait textures & tone-map fix cut Agrinion Selection MAE **`7.71 → 2.74`** (worst **`82.13 → 34.47`**); vehicle portraits show team trim; captured cities update their flag and roof trim to the capturing kingdom's color |
| World lighting, menus & replay toasts | sRGB texture filtering brightened roofs/units; Scenario map list `Side 1–4` shifted +4 px (`0.5379` MAE, worst `85.43`); glyph left-edge clipping across menus; replay toasts lingered on wall-clock time | Non-sRGB fixed-function sampling + shipped DDS mips improve **all 8 paired battle scenes**; Scenario map list MAE **`0.5379 → 0.0045` (`-99.2%`)**, Custom staging roster **`0.0000` MAE**, Loading description **`-90%`**, Options toggles **`-57%`**; replay toasts expire on simulation time |
| Battle FPS & UI frame-time spikes (`1600×900`, VSync off) | `253.5 FPS` (median `3.85 ms`, worst `27.12 ms`); Staging click peak `22.59 ms`; Lobby entry click `34.57 ms` (~2,700 static chunks) | **`265.6–278.3 FPS`** (median `3.47–3.56 ms`, worst **`13.75–17.29 ms`**); Staging peak **`9.61–9.97 ms`**; Lobby entry click **`6.62–6.76 ms`** (~1,198 static chunks, zero slow UI frames) |
| Scenario Editor | Terrain brush painting only; heights, water, and actor/prop placement unfinished | **Full height sculpting** (Raise, Lower, Plateau, Smooth, Add Noise), **Water editing** (surface level, waterbed depth, paint/drain), and **Actors/Starts/Props** (move, rotate, clone, delete, Z ground-snap) with live chunked hillshaded preview and unified byte-exact Undo/Redo |

#### Development 29 and 30 on 11 December 2026

[Development 30 instructions and limits](research/development30/README.txt) · [Two-client LAN test](research/development29/verify_lan.py) · [Corps HQ menu test](research/development29/verify_hq.py) · [Frame timing test](research/development29/measure.py)

Development 30 packages the fixes tested locally in Development 29. The Windows archive contains the client, launchers, instructions, license and a manifest with the source commit and file hashes.

- LAN now uses the active map's country rules and preserves choices during roster changes. Host and guest selected different countries and generals in two running clients, then started a head-to-head game.
- Commissioning an Infantry HQ returns the Corps HQ buttons immediately and keeps the order in the queue. Lobby notices and countdown icons are aligned inside the chat panel.
- Single-player Custom battles can resume from the pause menu or after restarting the game. The terrain editor uses the installed game's brushes, terrain swatches and labels.
- Airfield orders are enabled for players and AI. Campaign battle loading failures return control to the strategic map.
- LAN setup, recording metadata, interface textures and portrait decoding load in the background. New frame timings separate the cost of clicking from the time it takes to prepare a session.
- The [combat comparison tool](crates/aa-parity/examples/combat_trace.rs) replays four complete battles and groups differences shared across the original recordings. Corrections cover pursuit, pathfinding, repairs, resource consumption and impact timing.
- A full replay check confirmed 11 exact recordings, including Southern Europe F61 and F62. Both already matched on the pre-change build. Modded Southern Europe F37 advanced from 41 to 60 checkpoints. See [the full table](docs/film-playback.md).

#### Measuring button response and frame rate on Windows

Run `python -B research/development29/measure.py release/Development-38/AxisAlliesBevy.exe` from this folder. It uses temporary profiles, a fixed seed, a 1600×900 window and VSync off. The battle sequence selects the Corps, orders an Infantry HQ, pauses and resumes. A second run hosts a lobby on loopback. Leave UDP port 7290 available. The output folder holds per-frame CSV files, game logs and a lobby screenshot.

For other scenarios, set `AA_FRAME_PROFILE` to a new CSV path before launching. `elapsed_us` is the elapsed wall time between consecutive frames. `update_us` covers the main app schedule. The other columns overlap, with HUD and draw time included in the front end. Button release times measure the frame handling the click. A LAN session may still be preparing in the background.

#### Before and after: Development 27 → Development 28 (9 December 2026)

| Area | Before (Dev 27, 9 Dec 2026) | After (Dev 28, 9 Dec 2026) |
|---|---|---|
| Building & unit hover outlines | Buildings used a small frame that clipped tightly inside HQ/bunker footprints; trucks and soldiers showed no ground `FocusedCircle` on hover | Full-footprint **`FocusedSquare`** sizing frames Corps HQs, Division HQs, cities and AA bunkers; hovered trucks and regiment soldiers display **`FocusedCircle`** alongside **`BannerFocus`** corners |
| Selected buildings & banners | Selected buildings kept a permanent green `SelectedSquare` box; selected banners kept green `BannerFocus` corner brackets | Selected buildings show **health/supply bars only** (no `SelectedSquare`); selected banners show **`MoraleBar.NIF` only** with no green corners |
| Box selection priority | Drag-selecting over troops and deployed Division HQs or buildings mixed buildings into the troop selection | Box-selecting over troops and buildings (including deployed, unpacking, or packing Division HQs) selects **only mobile troops and trucks** |
| Unpack placement preview | Unpacking HQ placement preview rendered 50% see-through transparent | **100% solid opaque** model on legal ground and solid red tint on illegal ground |
| Follow-unit flag & enemy attack cross | Following a friendly unit showed no flag above its banner; attacking an enemy regiment showed no crossed rifles over the enemy banner, missed enemy soldier flashes, and could suppress the attack cursor | **3D waving team flag (`WaypointMoveActor.nif`)** floats directly on top of a followed unit's banner; **3D crossed rifles (`WaypointAttackActor.nif`)** float above targeted enemy banners/buildings (with no ground shadow), with working animated **`attack`** hover cursor and red target flash on banner + every alive enemy soldier |

#### Before and after: Development 26 → Development 27 (9 December 2026)

| Area | Before (Dev 26, 9 Dec 2026) | After (Dev 27, 9 Dec 2026) |
|---|---|---|
| Terrain & doodad GPU batching | ~1,976 separate terrain material pipelines; ~8,500 individual static doodad entities | **`<10` shared terrain pipelines**, 32×32 spatial terrain chunks, **`~250` frustum-culled static doodad chunks** |
| Shadows, shaders & per-frame overhead | 4096 shadow map, redundant shader fetches, 9× mid-loop HUD layouts, 1024×1024 every-frame fog upload | **2048 tighter shadow cascades** with live toggle, streamlined terrain/water shader, `Arc` string table, zero mid-loop UI layout churn, **512×512 @ 30 Hz fog upload**, guarded dirty updates |
| Hover & building selection visuals | Hovering trucks or soldiers showed a large green ground circle; selected buildings lost their ground frame when not hovered | **No hover circle under trucks or regiment units** (banner highlight only); buildings show tight rotated **`FocusedSquare`** corners on hover/flash and **`SelectedSquare`** while selected |
| Attacking enemies & order feedback | Hovering an enemy kept the plain arrow cursor; right-clicking an enemy followed without flashing the target or showing a red attack waypoint | Animated **`attack` / `bombard` / `repair` / `construct`** hover cursors, direct **Attack/Bombard** dispatch on right-click, red **`ViewFlash`** on targeted enemy banners/buildings, live tracking red attack/bombard waypoints |
| Building rally points & flag colors | No 3D rally point flag on the battlefield; right-clicking ground with a deployed Division HQ ignored rally points; waypoint flags were grey | **Waving 3D rally point flag (`RecruitRallyPoint.nif`)** for standalone buildings and deployed Division HQs; move and rally flags tinted in the **local player's faction color** |
| Audio & visual effects | Unlit flat tracks; missing night lights, contrails, enchantment glows, FoW audio/VFX gating, moving flares and building sounds | Terrain-conforming **lit tracks**, night window/spot/headlights, contrails, special-op glows, moving team flares, **FoW audio/VFX gating**, building sold/siege/repair/error sounds and end music |
| UI polish (HUD, Options, MP, WW2) | Tooltips blocked clicks; no wheel scroll/clipboard/caret in editboxes; Options audio/resolution inert; MP chat path broken; single-line server browser; missing WW2 purchase tooltips | Full **click-through tooltips**, wheel scrolling, Windows clipboard & caret editing, wired HUD badges/groups/hotkeys, live Options preview & resolution switch, working MP staging chat & sortable server browser, and WW2 tooltips/hotkeys |

#### Before and after: 19 November 2026 → 9 December 2026 (Development 26)

| Recording | Before (19 Nov 2026) | After (9 Dec 2026) | Change |
|---|---:|---:|---:|
| Original films matching every checkpoint to end | `7 / 62` | **`9 / 62`** | `+2` full films |
| `(1v1)MountianPass` (`F33`, 12,445 ticks) | `177 / 732` (tick 3,026) | **`732 / 732` (100% exact)** | **`+9,419` ticks** |
| `Southern Europe` (`F08`, random map) | `3 / 16` (tick 68) | **`16 / 16` (100% exact, 8/8 lanes)** | **`+206` ticks** |
| `(2v2)Market Garden` (`F43`) | `155 / 418` (tick 2,652) | **`381 / 418` (tick 6,494)** | **`+3,842` ticks** |
| `(2v2)Kursk` (`F44`, combat) | `126 / 1,318` (tick 2,159) | **`282 / 1,318` (tick 4,811)** | **`+2,652` ticks** |
| `(2v2)Berlin` (combat) | `164 / 1,187` (tick 2,805) | **`274 / 1,187` (tick 4,675)** | **`+1,870` ticks** |
| `(4FFA)Farmhouses` (`F20`, combat) | `109 / 1,818` (tick 1,870) | **`206 / 1,818` (tick 3,519)** | **`+1,649` ticks** |
| `Southern Europe` (`F42`) | `156 / 630` (tick 2,669) | **`245 / 630` (tick 4,182)** | **`+1,513` ticks** |
| `(2v2)Comrades` (combat) | `151 / 951` (tick 2,584) | **`234 / 951` (tick 3,995)** | **`+1,411` ticks** |
| `Saved battle` (`F36`) | `1 / 3,204` (tick 19) | **`11 / 3,204` (tick 235); `91 / 91` sampled ticks, 8/8 lanes `0` diffs** | **`+216` ticks, 8/8 lanes exact** |

## Architecture

A Cargo workspace of focused crates, roughly bottom to top:

| Crate | Purpose |
|---|---|
| `aa-formats`, `aa-assets`, `aa-resources` | Readers for the original archives and formats (including the Gamebryo NIF reader); asset access |
| `aa-rules` | The original TGI rules language and the native data-loading order |
| `aa-mapworld` | Original map loading |
| `aa-play` | **The playable battle:** game data, maps, custom setup, economy, recruiting, supply, movement, combat, morale, the computer opponent, the random map generator |
| `aa-bevy` | **The game application** uses Bevy 0.20.1 for menus, the HUD, camera, selection, orders, battle rendering and effects. It has its own Cargo workspace. |
| `aa-ui` | Menus and HUD elements that use the layout files in your game folder |
| `aa-animation` | Original model animation playback |
| `aa-numeric`, `aa-trig` | Arithmetic and trigonometry for repeatable simulation results |
| `aa-world`, `aa-simulation`, `aa-runtime` | World state, update queues and simulation scheduling |
| `aa-actors`, `aa-body`, `aa-combat`, `aa-movement`, `aa-navigation`, `aa-spatial`, `aa-heightfield`, `aa-zones`, `aa-mind`, `aa-economy`, `aa-production`, `aa-triggers` | Units, combat, movement, AI, production and scenario events |
| `aa-orders`, `aa-transfer`, `aa-netcode` | Player commands and the multiplayer protocol |
| `aa-eos` | Online play through Epic Online Services: sign-in, lobbies and a datagram link; the SDK is loaded at run time. Its own Cargo workspace |
| `aa-metagame` | The World War II strategic mode |
| `aa-editor` | The editor, from its first piece: the map file writer and the original's zlib 1.1.4 deflater |
| `aa-parity` | Films: reading, playing and recording them, and comparing a replay with the original |
| `aa-client` | The earlier wgpu client and asset viewer |

## Building and running

**Requirements**

- Windows, macOS or Linux with a compatible graphics driver. See [platform requirements](docs/releases.md#packages).
- [Rust](https://rustup.rs/) 1.97.1 or newer for the Bevy game client (Rust 2024 edition)
- Your own installed copy of **Axis & Allies (2004)**
- [Generated build tables](docs/releases.md#preparing-a-build) from a prepared development checkout. These are excluded from Git.

```bash
git clone https://github.com/haskbasirat/OpenAllies.git
cd OpenAllies
# Prepare the local build tables before continuing.
python -B research/release_inputs.py
cargo build --release -p aa-launcher --bin OpenAllies
cargo build --release --manifest-path crates/aa-bevy/Cargo.toml
```

Both programs compile with Epic Online Services by default. Source builds need the matching SDK library and product settings for Internet lobbies. See [Epic setup](crates/aa-eos/README.md). The repository does not include those files. LAN and direct address play work without them. Use `--no-default-features` for an offline build.

`aa-bevy` has its own Cargo workspace and lockfile so the game can update its graphics dependencies independently of the launcher and the older wgpu client. The rest of the workspace builds with `cargo build --release`.

> [!NOTE]
> If you just want to play, [download the launcher and game together](#download-development-48). The launcher guides you through preparing your local game files.

Run the game logic tests (the real-data tests need `AA_GAME_ROOT` pointing at your installed game):

```bash
cargo test -p aa-play --release
```

## Repository layout

```text
crates/      the Rust workspace
docs/        design notes, test plans, progress records, screenshots
research/    comparison scripts, test cases and results
HANDOFF.txt  running continuation log for developers
```

## Contributing

1. Describe the behaviour you observed and how to reproduce it.
2. Include a focused test or a side-by-side comparison for your change.
3. List what still has to be compared with the running original.
4. Never commit files taken from the original game.
5. Agree to the [Contributor Agreement](CLA.md): the project's owner owns accepted contributions and can relicense them.

## License

OpenAllies is licensed under the **Mozilla Public License 2.0**. See [`LICENSE`](LICENSE) for the full text.

> This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. If a copy of the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.

That notice applies to every source file in this repository. Versions published before this change were released under the GNU General Public License, version 3 or later, and remain available under it.

Contributions are accepted under the [Contributor Agreement](CLA.md).

The license covers the OpenAllies source code only. It does not cover the original game, whose files you need from your own copy.

## Legal

OpenAllies is an independent, non-commercial fan project. It is **not affiliated with, endorsed by or sponsored by** Hasbro, Wizards of the Coast, Avalon Hill, Atari or TimeGate Studios. *Axis & Allies* is a trademark of its respective owner. The original game was developed by TimeGate Studios and published by Atari in 2004.

This repository contains **no original game files**: no art, audio, video, maps, rules data, executables or recordings of the original program's behaviour. The screenshots, including the dimmed ones behind some menu pages, show OpenAllies running with the original game's assets from a legally owned copy. To use OpenAllies you need your own legally obtained copy of the original game.
