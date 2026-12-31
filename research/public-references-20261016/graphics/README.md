# Texture settings in Axis & Allies models

The review checked whether model conversion preserved three choices made by
the artist. These control how a texture behaves at its edges, how it is
filtered and which texture coordinates it uses. All seven materials in the
sample retained the expected information. The viewer did not yet use the
additional settings, so this result establishes no visible change.

## Public references and credits

| Project | Reviewed revision on `develop` | Commit date |
| --- | --- | --- |
| [niftools/nifskope](https://github.com/niftools/nifskope) | [3a85ac55e65cc60abc3434cc4aaca2a5cc712eef](https://github.com/niftools/nifskope/commit/3a85ac55e65cc60abc3434cc4aaca2a5cc712eef) | 2018-02-23 |
| [niftools/niflib](https://github.com/niftools/niflib) | [e29166183e23c3477fb7e08d4523dd111440947e](https://github.com/niftools/niflib/commit/e29166183e23c3477fb7e08d4523dd111440947e) | 2021-09-30 |

Niflib lists all three formats found in the earlier inventory, versions
4.2.2.0, 10.0.1.0 and 10.1.0.0. That listing alone cannot establish complete
compatibility. NifSkope previews also use their own display choices. A preview
cannot determine exactly how filtering or camera-facing objects should look
in Axis & Allies.

The review covered 18 selected files, including the notices. Both projects
carry BSD-style three-clause terms. NifSkope limits its notice to original
project material and identifies dependencies with separate licenses.
Niflib's referenced notice in `include/niflib.h` was also retained. The
review did not establish license terms for every dependency. No downloaded
software was built, run or incorporated. No bundled third-party library or
proprietary vendor SDK file was included.

## Earlier inventory

The previous survey covered 1,847 models and 11,035 mesh entries. It
retained 10,699 entries, of which 7,113 were outside the team-color group.
The following counts refer to those 7,113 entries and can overlap.

| Authored setting | Entries |
| --- | ---: |
| Texture clamped at the edge | 285 |
| Bilinear filtering without mipmaps | 165 |
| Nearest filtering without mipmaps | 1 |
| Replace mode | 58 |

That survey found no otherwise visible triangle geometry beneath a parent
marked as hidden, and no switch or level-of-detail nodes. This review did
not repeat the whole survey or establish which entries appear during play.

## What was tested

The seven material samples came from three original version 10.1.0.0
models, `IwoJimaBeachBunkerMG01`, `HealthBar` and `AssemblyLine`.
They included both clamped and repeating textures and one material without
base texture settings. The comparisons used the existing PyFFI reader.

The three settings survived conversion, including a separate test in which
the link to a texture was absent. Older material records gained no invented
defaults. All other material details matched the previous results, and the
original models remained unchanged.

- All three focused tests passed.
- The wider asset suite passed 16 tests and skipped one existing asset test.
- A separate check of the three models and the missing-link example passed.
  Formatting checks also passed for the reviewed files.

Tests were limited to assets. No existing converted models or releases were
regenerated. The review did not compare rendered pixels, change how textures
appear or test animation or camera-facing effects. See the
[independent review](independent-review.md) for the second comparison.
