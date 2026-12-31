# Gamebryo model and animation review

16 October 2026 · Historical results

The inventory covered 1,900 NIF files from the original game. PyFFI read all 1,900 files. A successful read does not establish that every model, texture and animation appears correctly in play.

| File format | Files |
| --- | ---: |
| 10.1.0.0 | 1,859 |
| 10.0.1.0 | 31 |
| 4.2.2.0 | 10 |

The review identified 354 camera-facing objects across 108 files. Camera angles, transparent materials and animated models still required visual comparisons. This review established no performance improvement or completion percentage.

## Reference versions and permissions

The references included the Gamebryo 1.1.2 evaluation package, 1.2.2.6 documentation and the [Gamebryo 2.6 version header](https://raw.githubusercontent.com/sigmaco/gamebryo-v2.6/master/CoreLibs/NiSystem/NiVersion.h). SDK versions and NIF file versions are separate. Both downloaded archives carried signed-agreement notices. No agreement or permission to redistribute their contents was verified. No SDK implementation was included in the release.

## Further results

* [Models, scene graph and NIF inventory](../research/gamebryo-reference-review-20261016/models/REVIEW.md)
* [Materials and authored-state audit](../research/gamebryo-reference-review-20261016/materials/README.md)
* [Material checks](../research/gamebryo-reference-review-20261016/materials/validation-queue.md)
* [Animation and controller coverage](../research/gamebryo-reference-review-20261016/animation/README.md)
* [Settlement geometry](../research/gamebryo-reference-review-20261016/native-geometry/README.md)
