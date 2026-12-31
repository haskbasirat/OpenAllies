# Model reference review — 2026-10-16

The existing PyFFI 2.2.3 reader opened all **1,900 models** in the local
copy of the original game with no read errors. The clearest gap involved
billboards, surfaces that turn toward the camera. The static models kept
their initial orientation. The review did not compare rendered images.

## 1. File versions

| NIF version | Files | Example in the original Data folder |
| --- | ---: | --- |
| 10.1.0.0 | 1,859 | `Bridges/LondonBridge/LondonBridge.nif` |
| 10.0.1.0 | 31 | `Buildings/Campaign/BeachMinePole/BeachMinePole.nif` |
| 4.2.2.0 | 10 | `Doodads/Shared/Waves/Waves01.nif` |

The Gamebryo evaluation SDK reports 10.1.0.0 in `NiVersion.h`. The older
files also matter. The reader already had a correction for texture coordinates
in version 4.2.2.0. OpenAllies used converted static models at this checkpoint.
Reading the inventory did not demonstrate direct loading of every object type,
handling of damaged files, or use of every model in gameplay.

References [SDK-H1, SDK-H9, SDK-D8 §Versioning Functions, NATIVE-1,
RUST-1, RUST-2, RUST-3, CONVERTER-1:25–44, SDK-H5, SDK-H6, RULES].

## 2. Camera-facing surfaces

The inventory contained **354 billboards in 108 files**. The converted
manifest listed 1,847 models, including 105 of those files and 340 of the
source billboards. A listing does not show which parts appeared on screen.

`Doodads/Temperate/TemperateLakeLilyFish/TemperateLakeLilyFish01.nif`
contains nine billboards. Each holds a four-vertex surface made of two
triangles. The Speaker model also has a billboard. The SDK describes five
orientation modes, but the static models did not preserve the mode or how
a surface should turn. A camera sweep around the lake lilies would help
check the visible effect.

References [CONVERTER-1:169–222, RUST-4:247–284, SDK-H10, SDK-D9
§§Description, Billboard Rotation Modes, Billboard Nodes and Rotations].

## 3. Visibility and detail

The SDK allows a parent to hide a whole group, a switch to select one child,
and camera distance or screen size to change the level of detail. In the
1,900 files, the reader found no switch nodes, no level-of-detail nodes and
no otherwise visible triangle meshes beneath a hidden parent.

These omissions in the static models therefore explained no observed defect
in that inventory. Objects created during play and visibility changes during
animation were outside the review.

References [CONVERTER-1:169–222, RUST-4:247–284, SDK-D2 §Culling Functions
938–950, SDK-D3 §Child Array Functions, SDK-D5, SDK-D6, SDK-H11–H14].

## 4. Why triangle counts differ

A strip can use repeated vertices to connect surfaces. These connectors
count as primitives but have no visible area. Across 4,800 strips the
inventory reported 1,005,230 primitives and 431,856 triangles after excluding
repeated-index triangles. The totals include helpers and shadows.

| Model or part | Strip length | Primitives | Remaining triangles |
| --- | ---: | ---: | ---: |
| LondonBridge | 1,638 | 1,636 | 556 |
| Road on LondonBridge | 723 | 721 | 350 |
| BeachMinePole, visible part | — | 122 | 87 |
| Waves01 | 4 | 2 | 2 |

The hidden selection box was separate from the visible pole. The lower
triangle count was expected. No loss of visible faces was established.
A test with one synthetic triangle could not verify multiple strips,
face orientation across connectors, or malformed inputs.

References [SDK-H5, SDK-D4 §§Description, NiTriStripsData Connectivity,
CONVERTER-1:207–214, PYFFI-1, PYFFI-2, RUST-3:34–62, RUST-6:43–53,114–131].

## 5. Visible bounds and collisions

The converted models retained a box around the vertices. The client also
had the authored sphere center for sorting. That center alone cannot tell
us the radius of the model, how far a group extends after it moves, or
whether a unit collides with it. Those questions still needed separate
checks. The [geometry review](../native-geometry/README.md) explains the
distinction for settlement walls.

References [RUST-3:157–168, RUST-4:145–174,210–217, CONVERTER-2:207–210,
CLIENT-1:865–904, SDK-H7, SDK-H8:72–99, SDK-H2:87–88,229–245,
SDK-H4:62–69,119–120, SDK-D2 §§Update Functions, Bounding Volume Functions,
SDK-D7].

## 6. Placement and scale

The SDK describes rotation, translation and uniform scale through a hierarchy.
The converted models stored final positions rounded to six decimal places.
The review found no error in the order of those transformations. It also
could not establish an exact match for nested rotations, extreme scales,
surface directions or moving attachments. The earlier actor-facing check
covered only placement.

References [SDK-H3, SDK-D1, SDK-D10, SDK-D2 §Transformation Functions,
CONVERTER-1:61–83,169–200, RUST-3:74–108, RUST-5:19–24, NATIVE-FACING].

## Local sources and credits

The model checks require original game files. The review used the local
`../reconstruction/assets/original/Data` directory from `rust-rebuild`.
The inventory contains observations about those files. It supplies no
game assets or engine content.

The local records use `source-citations.json` for archive members, source locations and section
references. SDK-H identifies a Gamebryo evaluation header and SDK-D an
HTML topic in the help archive. The SDK version cannot establish the
specific build or TimeGate changes in the game. SDK 1.2 and 2.6 were
outside this review.

<details>
<summary>Local model inventory and review files</summary>

| Local record | Associated review file |
| --- | --- |
| `research/gamebryo-reference-review-20261016/models/native-model-header-inventory.json` | `research/gamebryo-reference-review-20261016/models/scan_native_model_headers.py` |
| `research/gamebryo-reference-review-20261016/models/native-model-metadata-sample.json` | `research/gamebryo-reference-review-20261016/models/inspect_native_model_sample.py` |
| `research/gamebryo-reference-review-20261016/models/native-model-node-inventory.json` | `research/gamebryo-reference-review-20261016/models/scan_native_model_nodes.py` |
| `billboard-conversion-coverage.json` | Conversion reference `convert_models.py` |

</details>

| Source | SHA-256 |
| --- | --- |
| Gamebryo evaluation ZIP | `171e36a2d6ed8008b9d59711ebcf5ca3d906f7175d5843f821d6f15dc0feaa87` |
| Help archive | `2f02a4ffda66beac525fbf4d78bc2ab1697111b2522c444002c24e13c1f4453d` |
| TemperateLakeLilyFish01 | `3cdedf87250948b86f46a86db41f01d71f2a219e098dd65b3355a02d2de5669f` |
| LondonBridge | `ef94aabe28ff0d851e0c73be1a1ccdb69bab1bde0a9b0740bd2bb5cb7d1b1e2c` |

The review followed NATIVE-PORT-RULES. No SDK implementation or documentation
text was copied. No game, SDK program, build or Rust test ran. No production
code, assets, dependencies, releases or manifests changed.
