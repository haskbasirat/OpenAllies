# Animation browser coverage

The inventory matched **2,481 files** from the installed copy of the game to the local originals. These comprised 1,900 NIF models and 581 KF animation files. Of the models, 743 contained animation controllers of their own.

## What the browser could show

| Collection | Contents |
| --- | --- |
| Browser list | 46 models, 85 model and clip pairings, 69 distinct KF files |
| Separate game collection, outside the browser list | 58 rigs with 317 clips assigned to game roles |
| All cached rigs, including 41 staging duplicates | 145 rig files covering 99 source models and 98 distinct KF files |

**483 KF files** had no cached clip. All the cached clips came from separate KF files, so the browser also missed animation stored inside a model.

## Building destruction

The filename inventory counted 20 HQ death models, 5 corps death models and 77 building death models. None of the building death models appeared in the browser. A building can carry its destruction sequence in the model itself. Looking for a separate clip can miss the entire sequence.

The inventory also found 699 assets with changing Euler rotations, 374 with varying type 2 scale curves and 26 with [type 3 quaternion rotations](../native-curves/quaternion-scout/algorithm.md). The groups overlap. Opacity, visibility, texture changes, lighting and particles can all affect whether a sequence looks complete.

## Scope and records

This was a read-only inventory. It did not test playback, choose animation lists for gameplay or change assets and releases. The archived `aa-game` projection was outside the review.

The local records are `original-source-catalog.json`, `cache-coverage.json` and `hq-building-deaths.json`. The [Phase 3 animation review](../../phase3-animation/README.md) and its `animation-catalog.json` document known model and clip pairings. A matching filename alone is insufficient to assign an unresolved clip to a model.
