<p align="center">
  <img src="docs/assets/openallies-banner.svg" alt="OpenAllies: a remake of the Axis &amp; Allies (2004) RTS" width="100%">
</p>

<p align="center">
  <img alt="Language: Rust" src="https://img.shields.io/badge/language-Rust-b7410e?logo=rust&logoColor=white">
  <img alt="Edition 2024" src="https://img.shields.io/badge/edition-2024-6e5523">
  <img alt="Engine: Bevy 0.19" src="https://img.shields.io/badge/engine-Bevy%200.19-232326">
  <img alt="Platforms: Windows x64 today; Windows ARM64, macOS and Linux planned" src="https://img.shields.io/badge/platforms-Windows%20x64%20%C2%B7%20ARM64%20%C2%B7%20macOS%20%C2%B7%20Linux%20(planned)-2f6f9f">
  <a href="LICENSE"><img alt="License: MPL-2.0" src="https://img.shields.io/badge/license-MPL--2.0-3b7f2f"></a>
  <img alt="Status: playable test build" src="https://img.shields.io/badge/status-playable%20test%20build-c77d00">
</p>

**OpenAllies** recreates **Axis & Allies (2004)**, the real-time strategy game by TimeGate Studios, in Rust with the [Bevy](https://bevyengine.org/) engine.

The goal is a game so close to the original that a player can barely tell the difference. Every system follows the original game's own code (`AA.exe`) and every number comes from the original rules data. Menus, HUD, maps, models, animations and texts are read from the **original game files on your own installed copy**. No art, sound, video, maps or game data from the original are included in this repository.

> [!IMPORTANT]
> OpenAllies is a **work in progress**. You can play custom battles against the computer, try the campaign missions and the World War II strategic game, watch films recorded by the original game, and record your own. Multiplayer works between copies of OpenAllies over a LAN, a direct address, or online through Epic Online Services. The editor and saved battles are still missing, and most recorded games do not yet replay exactly as they happened. See [Project status](#project-status) and [Matching the original](#matching-the-original).

## Screenshots

| | |
|:---:|:---:|
| ![The main menu backdrop](docs/screenshots/main-menu.jpg) | ![The original Custom game setup screen](docs/screenshots/custom-setup.jpg) |
| The main menu backdrop (the menu and the logos are cropped out) | The original Custom game setup screen |
| ![The original random map options](docs/screenshots/random-map.jpg) | ![A battle at the Russian Corps HQ](docs/screenshots/battle.jpg) |
| The random map generator with the original options | Infantry fighting at a Russian Corps HQ: banners, flag, ground patch |
| ![A selected regiment and the unit panel](docs/screenshots/selection.jpg) | ![Regiment banners on Fall of Berlin](docs/screenshots/banners.jpg) |
| A selected regiment with the original HUD and unit panel | Floating regiment banners, own and enemy |

---

## Contents

- [Goals](#goals)
- [How it is built](#how-it-is-built)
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
| **Faithful** | The same rules, numbers and behaviour as the original: combat, movement, AI, economy, maps and the interface work as `AA.exe` does. |
| **Original assets** | Art, audio, video, maps and rules data are read from your installed game. |
| **Every platform** | The finished game is planned for **Windows (x64 and ARM64), macOS (Apple Silicon and Intel) and Linux**. Bevy and the rest of the code are cross-platform; today's test builds are Windows x64 only. |
| **64-bit and fast** | No 32-bit address-space ceiling. The exact ports cost more than the earlier approximations: 150 real regiments take about 5 ms a tick and 2,000 moving men 23 to 45 ms, against the game's 62.5 ms tick. |
| **No engine limits** | Fixed-size engine arrays, pools and caps become growable. Gameplay rules, like configured unit caps, keep their original defaults. |
| **Byte for byte** | The target is a game that matches the original exactly. Systems move onto exact ports of the original code one by one, staying playable throughout, and recorded games of the original prove how far each has come. |

## How it is built

Each system is written from the original game's code and data:

- **Read the original.** The game's functions are studied from its code and translated exactly into the `aa-*` crates of this workspace, each proven against the original code running in the [Unicorn](https://www.unicorn-engine.org/) emulator.
- **Run on the ports.** The playable game (`aa-play`) moves onto those exact ports system by system, and is playable at every step. Every number comes from the original rules files; nothing the original does not have is added. Original addresses are cited in the code.
- **Use the original look.** The original menus and HUD are built from the original layout files by the ported UI engine (`aa-ui`) and drawn in Bevy. Models, animations, terrain transitions and textures are the original files.
- **Compare with the original.** Behaviour is checked against the running original game: screenshots, unit speeds, damage, recruit times, AI timelines. The strictest test is a recorded film of the original: its checkpoints show exactly where the two games first differ.

The rules for the exact ports are in [`docs/NATIVE-PORT-RULES.md`](docs/NATIVE-PORT-RULES.md).

## Project status

Legend: ✅ working, 🚧 in progress, ⏳ not started.

| Area | Status | Notes |
|---|:---:|---|
| Original menus, setup screen, loading screen | ✅ | Main menu with the original video, Single Player, the Custom staging screen, Random Map and scenario dialogs |
| Random map generator | ✅ | Exact on the standard data: all 12 maps compared equal the original's world. Mods with their own random map folder are not exact yet |
| Original maps | ✅ | All 80 original maps load |
| In-game HUD | ✅ | Economy bar, unit panel, action buttons, minimap, message log, game menu, scaled tooltips, group panel, blinking pause banner, active button highlights, clickable control groups and HQ regiment slots |
| Camera, selection, orders | ✅ | The original camera; click, box and double-click selection; right-click move, direct attack/bombard and building rally points; context cursors (`attack`, `bombard`, `repair`, `construct`), target flash, guard/retreat/explore/group orders and right-drag move facing |
| Economy, recruiting, research, supply | ✅ | Income and upkeep, recruit queues, truck deployment, supply zones, city capture |
| Fog of war | ✅ | The original's zones on every building, regiment and city, on the map and the minimap, gating both world VFX and audio |
| Movement and pathfinding | 🚧 | Units and regiments run on exact ports: the ground step and the unit and regiment Minds, with regiments on the original route solver. Lone units still use a simpler route, and collisions are still being matched |
| Combat and morale | 🚧 | Fights run on the unit and regiment Minds and the exact Performer: damage rules, zones of control, morale, routing, entrenchment and experience. Results are close to the original's, not yet the same |
| Computer opponent | 🚧 | The original AI generals, goal engine and recruit planner, giving the original's kinds of orders. Its decisions are not yet the original's, and its early army is a little smaller |
| Unit banners and selection marks | ✅ | The original banner model and decals, health/morale/supply bars, `0x44B7F0`/`0x878790` building `FocusedSquare` and unit `FocusedCircle` ground decals, opaque placement previews, team-colored move/follow/rally flags and 3D crossed-rifle attack waypoints |
| Rendering | ✅ | Bevy: original models, animations, spatially chunked terrain with shared pipelines, merged static doodad chunks, tuned directional shadows, ground detail textures, lit ground-hugging tracks and buildings flattening the ground under them |
| Effects | ✅ | Building ground patches, waving flags, weapon/tracer/flamethrower/rocket effects, contrails, night window/spot/headlights, special-op enchantment glows, rising construction, weather and moving team flares |
| Sound and music | ✅ | Battle sounds with Fog-of-War gating, unit and Corps HQ general voices, building sold/siege/repair/error sounds, menu music, win/loss end music and live Options volume preview |
| Films: watching | 🚧 | The full film screens: list, viewing any side, speed, end of film, scoring and replay. Most films drift from what really happened partway through: see [Matching the original](#matching-the-original) |
| Films: recording | ✅ | Battles record films in the original's format, and the original game can open them |
| Campaign missions | 🚧 | Mission list, saved progress, scripts, scripted cameras, movies, debriefing. Tutorial 1 completed all eight objectives and Battle of the Bulge reached scripted victory in automated playthroughs. All 26 campaign maps ran their opening 30 seconds in simulation with the scripted general abilities loaded. Full mission playthroughs are still being verified |
| World War II | 🚧 | The strategic map, buying armies with purchase hover tooltips, fighting battles and returning to the map, saves, politics, hotkeys and map cursors. The original's own saved campaigns load too |
| Multiplayer | 🚧 | LAN with an aligned sortable double-click server browser, Join Direct by address or host name, and online play through Epic Online Services (optional `eos` feature). Staging chat, MoveHere, AI general swaps and custom map transfer with checksum verification work. Tested between two copies on one PC; not yet tried between two PCs. No host migration. The original can join our staging screen but cannot launch with us |
| Saved games | 🚧 | Saved worlds load well enough to start films of saved games. The save writer re-encodes every one of the original's saves exactly, but does not yet write a live battle, so Save and Load are still grey |
| Editor | 🚧 | Only the start: a port plan ([`research/phase8-editor/README.txt`](research/phase8-editor/README.txt)) and the map file writer, which rebuilds every shipped map byte for byte. No editor screens yet |
| Windows ARM64, macOS, Linux | ⏳ | Planned for the finished game; today Windows x64 only |

Each system lists the behaviours still to be compared with the original game; dated progress notes live in [`HANDOFF.txt`](HANDOFF.txt) and [`docs/`](docs/).

## Matching the original

An original film records orders and periodic synchronization checkpoints. OpenAllies replays the orders and compares its computed checkpoint values with the recording. A difference identifies the first checkpoint where the simulation has drifted. Separate traces compare details such as unit positions, health and supply.

The 19 November 2026 sweep covered 62 recordings (updated 9 December 2026 for Development 26), including eight that start from saved battles. The accuracy check stops at the first differing checkpoint or runs through the last recorded tick. [See the result for each film.](docs/film-playback.md)

| Test | Result |
|---|---|
| A 2-against-2 Berlin film, matching checkpoints in order | **266 of 266**: all recorded checkpoints match, up from 32 at the start of November and 140 in Development 24. This film has almost no fighting |
| Real recorded films that open | **52 of 62**. The other 10 refuse with the original's own messages (9 made by another version of the game, 1 never finished) |
| Original recordings matching every checkpoint to the end | **9 of 62**, including `(1v1)MountianPass` (732 of 732 over 12,445 ticks) and a Southern Europe random-map recording (16 of 16, all 274 sampled ticks across all eight simulation lanes). Another recording ended after four ticks with no checkpoint to compare. Of the 52 that opened, 42 diverged at a recorded checkpoint |
| A longer Berlin game played by a person | **271 of 271** over the full 13,859-tick recording |
| Saved-battle replay | One saved-battle recording matches all **91 of 91** sampled ticks across all eight simulation lanes (combat, economy, existence, fog, movement, production, random stream and supply), and a late-game saved battle matches with zero differences in supply and production |
| Films recorded by OpenAllies, replayed in OpenAllies | **Every checkpoint**: 204 of 204 and 240 of 240 in the runs checked, with real fighting |
| Random map generator | **12 of 12** maps compared equal the original's world: every object, both height layers, tiles and the final random state |
| Films we record, opened in the original | The original opens them. A Berlin game between computers, recorded by OpenAllies, plays in the original with every checkpoint in sync: 117 of 117 in the latest run |
| Fighting, 4 films with real battles: units reaching zero health, ours against the original | 8 / 27, 82 / 107, 94 / 119, 129 / 133. These numbers move a lot with small fixes, because the games have already drifted apart before the fighting starts. The first film is far off |

The four combat recordings now stay exact through tick 3,519 on Farmhouses (206 of 1,818 checkpoints, up from tick 1,870), 3,995 on Comrades (234 of 951, up from 2,584), 4,811 on Kursk (282 of 1,318, up from 2,159) and 4,675 in a separate Berlin battle (274 of 1,187, up from 2,805), while Market Garden reaches tick 6,494 (381 of 418) and Southern Europe reaches tick 4,182 (245 of 630). Earlier investigations cover [movement and state differences](research/byte-exact/PARITY-CENSUS.md) and [film playback](research/byte-exact/FILM-PLAYBACK.md).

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
| 9 Dec 2026 | Development 28 | **Exact native selection, hover, placement & waypoint parity** (all verified directly from `AA.exe` functions): exact `0x44B7F0`/`0x878790` oval ground-slice `FocusedSquare`/`FocusedCircle` sizing, removed `SelectedSquare` on selected buildings (`0x4590A9`) and green corners on selected banners (`0x458ED0`), restored `FocusedCircle` on hovered trucks/units (`0x455030`), fixed box selection to ignore buildings and deployed HQs when troops are inside the box (`0x6406C0`/`0x4D12C0`), made unpack previews solid opaque (`0x693AE0`), added 3D waving follow flags (`WaypointMoveActor.nif`) and 3D crossed rifles (`WaypointAttackActor.nif`) above target banners (`0x6252A0`/`0x624F80`), fixed attack cursor & recursive red target flash on enemy regiments (`0x459600`); Berlin 2v2 unchanged at `266 / 266` |

#### Before and after: Development 27 → Development 28 (9 December 2026)

| Area | Before (Dev 27, 9 Dec 2026) | After (Dev 28, 9 Dec 2026) |
|---|---|---|
| Building & unit hover outlines (`0x44B7F0`, `0x878790`, `0x455030`) | Buildings used a small `1.08×` AABB frame that clipped tightly inside HQ/bunker footprints; trucks and soldiers showed no ground `FocusedCircle` on hover | Exact native **`0x878790` ground-slice + `0x44B7F0` `1.5×` oval** sizing frames full Corps HQ, Division HQ, city and AA bunker footprints; hovered trucks and regiment soldiers display **`FocusedCircle`** alongside **`BannerFocus`** corners |
| Selected buildings & banners (`0x458ED0`, `0x4590A9`) | Selected buildings kept a permanent green `SelectedSquare` box; selected banners kept green `BannerFocus` corner brackets | Selected buildings show **health/supply bars only** (no `SelectedSquare`, matching `0x4590A9`); selected banners show **`MoraleBar.NIF` only** with no green corners (`banner_selection_vfx = empty.NIF`) |
| Box selection priority (`0x6406C0`, `0x4D12C0`, `0x4D10A0`) | Drag-selecting over troops and deployed Division HQs or buildings mixed buildings into the troop selection | Deployed/unpacking/packing HQs and static building organizations classify as immobile `Plain` (`0x20`), so box-selecting over troops + buildings selects **only mobile troops and trucks** |
| Unpack placement preview (`0x693AE0`, `0x693A10`) | Unpacking HQ placement preview rendered 50% see-through transparent | **100% solid opaque** model on legal ground and solid red tint `(1, 0, 0)` on illegal ground, matching original `AA.exe` |
| Follow-unit flag & enemy attack cross (`0x6252A0`, `0x624F80`, `0x459600`) | Following a friendly unit showed no flag above its banner; attacking an enemy regiment showed no crossed rifles over the enemy banner, missed enemy soldier flashes, and could suppress the attack cursor | **3D waving team flag (`WaypointMoveActor.nif`)** floats directly on top of a followed unit's banner; **3D crossed rifles (`WaypointAttackActor.nif`)** float above targeted enemy banners/buildings (casting no ground shadow), with working animated **`attack`** hover cursor and recursive red target flash on banner + every alive enemy soldier |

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
| `aa-bevy` | **The game application** on Bevy 0.19: menus and HUD, camera, selection and orders, battle drawing, effects. It is its own Cargo workspace (see below) |
| `aa-ui` | Port of the original UI engine, driven by the original layout files |
| `aa-animation` | Original model animation playback |
| `aa-numeric`, `aa-trig` | Exact x87 arithmetic and the original's trigonometry (for the exact ports) |
| `aa-world`, `aa-simulation`, `aa-runtime` | The exact-port world: native update queues, scheduling, the authoritative world |
| `aa-actors`, `aa-body`, `aa-combat`, `aa-movement`, `aa-navigation`, `aa-spatial`, `aa-heightfield`, `aa-zones`, `aa-mind`, `aa-economy`, `aa-production`, `aa-triggers` | Exact ports of the original systems, the reference for `aa-play` |
| `aa-orders`, `aa-transfer`, `aa-netcode` | Player commands and the multiplayer protocol |
| `aa-eos` | Online play through Epic Online Services: sign-in, lobbies and a datagram link; the SDK is loaded at run time. Its own Cargo workspace |
| `aa-metagame` | The World War II strategic mode |
| `aa-editor` | The editor, from its first piece: the map file writer and the original's zlib 1.1.4 deflater |
| `aa-parity` | Films: reading, playing and recording them, and comparing a replay with the original |
| `aa-client` | The earlier wgpu client and asset viewer |

## Building and running

**Requirements**

- Today: Windows 10 or 11, x64, with a Vulkan or DirectX 12 graphics driver. Windows on ARM, macOS and Linux are planned for the finished game
- A recent stable [Rust](https://rustup.rs/) toolchain (Rust 2024 edition, `rust-version = "1.88"`)
- Your own installed copy of **Axis & Allies (2004)**

```bash
git clone https://github.com/haskbasirat/OpenAllies.git
cd OpenAllies
cargo build --release --manifest-path crates/aa-bevy/Cargo.toml
```

Online play through Epic Online Services is an optional feature, `--features eos`. It needs Epic's SDK library beside the program and the product's settings at run time, none of which are in this repository; see [`crates/aa-eos/README.md`](crates/aa-eos/README.md). Without it, LAN and direct address play work as they are.

`aa-bevy` is a separate Cargo workspace on purpose: Bevy's shader tooling enables a feature of a shared dependency that breaks the older wgpu client when both are built together. The rest of the workspace builds with `cargo build --release`.

> [!NOTE]
> The game reads the original data from your installed game and from a local folder prepared from it (the extracted original assets and converted models and textures). None of that data is in this repository, and a single setup tool that prepares it from a game installation is still to come. Until then, running from a fresh clone needs that local preparation first.

Run the game logic tests (the real-data tests need `AA_GAME_ROOT` pointing at your installed game):

```bash
cargo test -p aa-play --release
```

## Repository layout

```text
crates/      the Rust workspace
docs/        design notes, porting rules, progress records, screenshots
research/    oracle scripts (Python + Unicorn), notes and per-area findings
HANDOFF.txt  running continuation log for developers
```

## Contributing

1. Find the original behaviour in the game's code and data, and cite the native addresses.
2. Follow the original's steps, rules and order; take every number from the original data.
3. Never add features or interface elements the original does not have.
4. List what still has to be compared with the running original.
5. Never commit files taken from the original game.
6. Agree to the [Contributor Agreement](CLA.md): the project's owner owns accepted contributions and can relicense them.

## License

OpenAllies is licensed under the **Mozilla Public License 2.0**. See [`LICENSE`](LICENSE) for the full text.

> This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. If a copy of the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.

That notice applies to every source file in this repository. Versions published before this change were released under the GNU General Public License, version 3 or later, and remain available under it.

Contributions are accepted under the [Contributor Agreement](CLA.md).

The license covers the OpenAllies source code only. It does not cover the original game, whose files you need from your own copy.

## Legal

OpenAllies is an independent, non-commercial fan project. It is **not affiliated with, endorsed by or sponsored by** Hasbro, Wizards of the Coast, Avalon Hill, Atari or TimeGate Studios. *Axis & Allies* is a trademark of its respective owner. The original game was developed by TimeGate Studios and published by Atari in 2004.

This repository contains **no original game files**: no art, audio, video, maps, rules data, executables or recordings of the original program's behaviour. The screenshots show OpenAllies running with the original game's assets from a legally owned copy. To use OpenAllies you need your own legally obtained copy of the original game.
