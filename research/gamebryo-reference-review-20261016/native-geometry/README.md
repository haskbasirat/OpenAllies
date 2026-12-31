# Settlement size and visible geometry

Gamebryo reference review · 2026-10-16

A settlement's walls and its visible model answer different questions.
The wall layout determines the space the settlement needs on the map.
The model's bounding sphere helps the renderer decide what may be visible.
Using that sphere to size the settlement would ignore its gates, wall
segments and corners.

## What the review established

- The configured wall diameter gives a starting radius. The final fit also
  depends on the first wall set's segment and gate widths and corner radius.
  For a rectangular segment, its width and the radius of a circle enclosing
  it are different measurements.
- The layout can share shape definitions with placeholders. A change to
  one shared shape can affect later calculations.
- With no levels, the result uses the fitted radius. With levels, it also
  includes the first wall set's corner radius and an allowance of about
  2.0001 map units.

The review did not verify the final numerical results or the order in which
all shared definitions take effect. It did not settle how the game updates
visible bounds as objects move. Object initialization, map placement,
visibility and adding objects to the live world remained separate tasks.

## What the Gamebryo references describe

| Topic | Relevant distinction | Evaluation SDK citations |
| --- | --- | --- |
| Bounding spheres | A center and radius describe a sphere. The declarations alone do not specify how multiple spheres are combined. | `NiBound.h:25-50,75-77`, `NiBound.inl:17-50` |
| Objects in a scene | A child's local position and its final position in the world can differ. | `NiAVObject.h:55-88,229-245`, `NiAVObject.inl:77-187` |
| Updating bounds | A group of objects and an individual mesh can update their visible bounds differently. | `NiAVObject.inl:211-215`, `NiNode.h:63-69`, `NiGeometry.h:130` |
| Groups | A parent can cover its entire group of children, and some child slots can be empty. | `NiNode.h:38-49,106-120`, `NiNode.inl:28-46` |
| Meshes | A mesh has its own model bounds before placement in the world. | `NiGeometry.h:41-54,137`, `NiGeometry.inl:17-61`, `NiGeometryData.h:65-68,205-213` |
| Triangles | Mesh triangles describe visible surfaces. They do not specify wall spacing. | `NiTriBasedGeom.h:20,35-51`, `NiTriBasedGeom.inl:17-40` |
| Placement | Parent rotation, uniform scale and translation all affect a child's position. | `NiTransform.h:20-33`, `NiTransform.inl:15-28`, `NiPoint3.h:20-23` |

## Sources and limits

The local Gamebryo evaluation archive was
`<game root>\reconstruction\references\gamebryo-archives-20261016\Gamebryo-1.1.2-Evaluation.zip`
(SHA-256 `171e36a2d6ed8008b9d59711ebcf5ca3d906f7175d5843f821d6f15dc0feaa87`).
`SDK/Win32/Include/NiVersion.h:18-21` reports version 10.1.0.0. A matching
version number does not establish the exact game build or TimeGate's
changes. The later 1.2 SDK was outside this review.

The local `member-index.json` lists 19 SDK headers and inline files.
`Documentation/HTML/Gamebryo_1_1.chm` was inventoried only. The review
makes no claims about its topics. The local record `native-evidence.json`
covers the original game and v14. The seven comparisons recorded there
agreed, but they do not establish equal behavior in play.

Project references include `docs/NATIVE-PORT-RULES.md`,
`docs/DEVELOPMENT-09-CHECKPOINT.txt`, `crates/aa-rules/src/objects.rs:12,20`,
`crates/aa-rules/src/native_object_definition.rs:15` and
`crates/aa-spatial/src/geometry.rs:70`.

This was a read-only review. No SDK source was copied, no engine or tests
were run, and no runtime, dependencies, release or original assets changed.
