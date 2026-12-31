# Animation reference review — 2026-10-16

The most useful test case for a change of animation was a battleship firing
different barrels. The infantry clips in this review all animated the same
parts, so they could not reveal what happens when a new clip leaves part
of a model untouched.

The review covered existing records for the original game. It did not run
an animation, repeat the earlier tests or change the game.

## A01 — Animation data

The Gamebryo evaluation SDK describes position, rotation and scale as
separate channels. The reviewed clips used this keyframe family. At the
time, OpenAllies played a limited set of converted clips. It did not
support every model or animation format described by the SDK.

## A02 — Active and managed playback

A controller can be active and can also be updated by an animation manager.
These are separate settings. One diagnostic called a controller inactive
when it was checking management. The clock also used different terminology
for the SDK's start and stop mode. These wording differences did not
establish a playback error.

## A03 — Playback timing

The earlier clock tests covered **72 sequences and 1,152 calls** across
24-bit, 53-bit and 64-bit precision. They checked both elapsed time and
the clock state between calls. The game also showed a fourth cycle setting
that behaved like holding the final frame. The evaluation SDK names only
three modes. The existing results cover the clock alone.

## A04 — Repeating and reversing a clip

An individual controller can play forward and back. The SDK's sequence
settings allow looping or holding the last frame. The preview's loop
switch does not establish which option a unit uses during gameplay.
A clip's start time, intended duration and character speed can also affect
its timing.

## A05 — Keyframe coverage

In the infantry clips, 410 populated channels lacked a key at one or both
ends of the playback range. **Every one contained a single constant key.**
All channels with multiple keys in both collections included both endpoints.
The separate preview collection had no endpoint mismatches.

The player supported linear changes and a limited set of constant rotations.
The review left curved motion, changing Euler rotations and the precision
of rotation between nearly identical poses unresolved.

## A06 — How a pose moves the model

Bones can share influence over a vertex. The SDK expects the weights for
each vertex to add up to one. The reviewed models used compatible
coordinate spaces, including the parent of the root bone. The review did
not establish exact vertex positions or surface directions in motion.

## A07 — Switching animations

| Collection | Rigs / clip bindings | Source clips | Tracks | Empty channels | Switches dropping a channel |
| --- | ---: | ---: | ---: | --- | ---: |
| Live infantry | 5 / 20 | 4 | 460 | 420 scale | 0 of 60 |
| Preview families | 41 / 65 | 65 | 385 | 83 scale, 99 rotation | 20 of 124 |

All 20 switches that dropped a populated channel belonged to
**HiResUSABattleshipTexas**. Its five recoil clips animate different barrels.
For example, Recoil2 leaves out the Barrel1A and Barrel1B movements in
Recoil1. The reviewed player returns those barrels to their resting pose.
Whether the game keeps the previous pose, blends or resets the barrels was
still open. The counts describe the clips, without observing any transition
in play.

## A08 — Choosing a clip in the game

Gamebryo supports multiple sequences in one KF file and includes tools for
choosing clips by event. The reviewed export supported a single sequence.
The SDK cannot establish how the game selects a clip, assigns priority,
times a sound or attaches an effect.

## A09 — Sharing a model

Two actors can share a mesh while showing different poses. Existing pose
checks did not cover changes in detail, visibility or the timing of scene
updates. See the [model review](../models/REVIEW.md) for the separate
checks on static models.

## A10 — Building and vehicle effects

The earlier inventory recorded **2,481 files** with no parse errors, made
up of 1,900 NIF models and 581 KF animations. The review used those counts
without reading the assets again. The pose player did not cover the
following effects.

| Controller | Effect | Instances | Files |
| --- | --- | ---: | ---: |
| NiVisController | Visibility | 1 | 1 |
| NiAlphaController | Transparency | 665 | 179 |
| NiTextureTransformController | Moving, rotating or scaling a texture | 56 | 42 |
| NiMaterialColorController | Material color | 14 | 5 |
| NiFlipController | Changing textures | 5 | 5 |

The only visibility controller belonged to the turret in
`Units/USA/USATankCO/USATankCODeath.nif`. The record lists one key but
omits its value, so the review could not say whether the turret was visible.

All **119 building pack and unpack models** used changing Euler rotations.
They contained 4,407 keyframe controllers, 39 transparency controllers in
26 files, 30 look-at controllers in 10 files and 8 path controllers in
6 files. None used a visibility controller. For example,
`GBRBrigadeArtilleryPack.nif` combines transparency with changing rotation.
A correct pose alone cannot establish that the complete effect plays.

## Sources and credits

The review refers to the original game's assets and the Gamebryo 1.1.2
evaluation SDK. Its `NiVersion.h` lists 10.1.0.0 [H01, lines 17–21].
Matching version numbers do not establish the exact build or TimeGate's
changes. The 1.2 and 2.6 releases were outside the review. The evaluation
headers did not include `NiTransformController.h` or
`NiTransformInterpolator.h`.

| Local source | SHA-256 |
| --- | --- |
| `Gamebryo-1.1.2-Evaluation.zip` | `171e36a2d6ed8008b9d59711ebcf5ca3d906f7175d5843f821d6f15dc0feaa87` |
| `Documentation/HTML/Gamebryo_1_1.chm` | `2f02a4ffda66beac525fbf4d78bc2ab1697111b2522c444002c24e13c1f4453d` |

The archive's `README.txt` and `download-manifest.json` identify the local
material. The project review refers to `docs/NATIVE-PORT-RULES.md`.
Only paraphrases are included here. No SDK software, sample, installer,
exporter, test or build ran. The review changed no runtime, converted file,
dependency, release or original game file.

<details>
<summary>Reference key and citations by finding</summary>

The local `evidence-index.json` identifies each SDK header (H) and help
topic (D), including paths, original line numbers and hashes. Project
references are relative to `rust-rebuild/`. The channel counts are in
`cached-channel-audit.json` with `audit-cached-channels.py`. The controller
counts are in `controller-coverage-audit.json`.

- **A01** — H04 26–92, H05 20–28 and 78–90, H06 23–107, D03 §Description/Update 48–86. `crates/aa-animation/tools/export_original.py:69–103`, `crates/aa-animation/src/lib.rs:278–288,375–421`.
- **A02** — H02 38–96 and 175–195, H03 15–55 and 130–155, D08 §Supported Member Functions 397–470. `crates/aa-animation/src/controller_clock.rs:1–4,58–73`, `crates/aa-client/src/live_animation.rs:177–180`.
- **A03** — H02 60–67, H03 130–145. `research/phase7-live-animation/native_controller_clock.py:1–15,17–34`, `crates/aa-animation/tests/controller_clock.rs:5–35`, `research/phase7-live-animation/FINDINGS.txt:4–5`, `crates/aa-animation/src/controller_clock.rs:101–140`.
- **A04** — H18 93–126, H19 95–148, D04 §Cycle/Offset 224–297. `crates/aa-animation/src/runtime.rs:189–210`, `crates/aa-animation/src/controller_clock.rs:147–161`, `crates/aa-client/src/live_animation.rs:247–275`, `crates/aa-animation/src/lib.rs:426–444`, `crates/aa-client/src/animation_preview.rs:277–324`.
- **A05** — D02 §Requirements 44–92, H07 38–45 and 70–82, H08 29–42 and 62–70, D09 §Order 147–168. `crates/aa-animation/src/lib.rs:166–187,195–223,375–396,399–418`, `crates/aa-animation/tools/export_families.py:18–24`, `research/animation-phase2/README.md:41–46,79–90`.
- **A06** — H09 20–33, H10 15–28, H11 38–75, H12 100–142, H13 31–62, H14 45–72 and 91–110, D05 §Custom Skinning/Notes 240–405, D06 §BoneData/Weights 131–141, 200–214 and 412–428. `crates/aa-animation/tools/export_original.py:57–62`, `crates/aa-animation/src/lib.rs:272–277,326–364,479–531`, `crates/aa-client/src/live_animation.rs:28–38`.
- **A07** — H17 34–58, H18 131–159 and 191–240, H19 79–93, H23 20–21, D11 §Activation/Notes 207–220 and 455–519, D01 §Time Controllers 66–76. `crates/aa-animation/src/lib.rs:247–263,446–448,473–483`, `crates/aa-client/src/live_animation.rs:255–260`, `research/phase7-live-animation/INTEGRATION.txt:10–12`.
- **A08** — H21 48–103 and 145–182, H22 65–118, D04 §Creation 90–129, D16 §Description 44–84, D15 §Guidelines 62–107. `crates/aa-animation/tools/export_original.py:69–71`, `crates/aa-client/src/live_animation.rs:151–195`, `crates/aa-animation/src/definitions.rs`, `research/phase7-animation-runtime/FINDINGS.txt:19–39`.
- **A09** — H15 21–43, H24 67–84 and 137–138, D12 §Constructors 65–115, D10 §Requirements 44–76. `crates/aa-animation/src/lib.rs:59–68`, `crates/aa-client/src/live_animation.rs:284–320`.
- **A10** — D17 §Update 69–79, H28 39–41, H30 21–23, H31 23–42, H32 23–54, H33 30–50. `research/phase3-animation/source-inventory.json:796498`, `research/phase3-animation/animation-catalog.json:1088,51909`, `crates/aa-animation/tools/export_original.py:73–81`, `crates/aa-animation/src/lib.rs:375–388`, `crates/aa-client/src/animation_preview.rs:286–311`, `crates/aa-client/src/live_animation.rs:284–320`. See also `controller-coverage-audit.json` sections `visibility_controller_details` and `building_pack_unpack`.

</details>
