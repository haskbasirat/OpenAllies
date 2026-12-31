# Phase 2 infantry animation preview

The model inspector supports **five infantry models and four shared clips** from the original game. Previewing the models requires the corresponding files from a local installation.

| Model | Rig nodes | Visible meshes | Vertices |
| --- | ---: | ---: | ---: |
| USAInfantry | 29 | 2 | 230 |
| GERInfantry | 29 | 2 | 259 |
| GBRInfantry | 29 | 2 | 259 |
| JPNInfantry | 29 | 2 | 259 |
| RUSInfantry | 29 | 2 | 259 |

Each model can play Idle, Jog, Attack1 and Die1. Each clip lasts one second and has 23 animation tracks. The body uses 15 bones, and the attached rifle is a separate mesh. The inspector can loop a clip or hold its last pose.

## What the checks covered

Four Rust tests compared **105 poses** with an independent Python/PyFFI reference. The comparison included five starting poses and five sample times for each of the 20 model and clip pairings. Positions and surface normals were checked within a tolerance of `1e-5`. Other checks covered visible movement, unchanged mesh structure, loop and hold behavior, and rejection of invalid data.

The source collection contained 581 KF files. The tests used the original NIF and KF data. Earlier rounded exports and five 15-frame-per-second previews were excluded. The original and previously converted assets were unchanged.

## Limits

The final left-calf rotation in Attack1 differs slightly from a unit quaternion. The inspector keeps the authored value when holding the last pose. The original game's treatment of that irregularity remains unconfirmed.

Changing Euler or spline curves, custom playback frequency or phase, and missing model links are unsupported in this subset. The checks did not cover blended animations, visibility or material changes, switching detail levels, movement through the world, game events or multiplayer timing. Rendering and visual acceptance were separate client checks.

The cache is recorded under `rust-rebuild/assets-cache/animation/<nation>Infantry.rig.json`. The [Phase 3 review](../phase3-animation/README.md) covers the later expansion to additional model families.
