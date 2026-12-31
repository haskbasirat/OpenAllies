# Axis & Allies field of view review

**October 16, 2026.** AlphaYellow's public fix describes wider framing on
displays with a different aspect ratio from the original 4:3 view. The review
found a potential problem with when the fix applies its aspect correction.
It did not establish how the released fix behaves on a running game.

## What the comparison showed

Four checks covering resolution, aspect ratio and field of view each had a
single match in both the original game and v14. The camera comparison agreed,
but parts of the resolution change differed. The match alone cannot establish
that the fix works with both releases.

In the reviewed revision, the conditions for applying the aspect correction
appear reversed. A successful compatibility check could skip the correction,
while a failed check could allow an attempt. This finding is limited to the
reviewed text. No failure was reproduced on screen. See the
[pinned source](https://github.com/alphayellow1/AlphaYellowWidescreenFixes/blob/99a5f300685bb9a505eea7cf12e7dad3ee61875f/source/fixes/Axis%26AlliesFOVFix/dllmain.cpp) and the associated [helper](https://github.com/alphayellow1/AlphaYellowWidescreenFixes/blob/99a5f300685bb9a505eea7cf12e7dad3ee61875f/includes/helper.hpp).

## Zoom and field of view

Camera distance and the angle of the view are separate settings. The v14
baseline raised the maximum camera distance from 1.4 to 2.1. That change
does not establish that a field of view correction is present.

At this checkpoint the model and map viewer used a 43-degree vertical field
of view, a 40-degree camera angle and map zoom limits of 0.7 to 2.1. Those
viewer settings had not been verified against the game. Framing, zoom,
mouse selection and Windows display scaling still needed separate visual
tests.

## Reference and license

The supplied [source page](https://github.com/alphayellow1/AlphaYellowWidescreenFixes/blob/main/source/fixes/Axis%26AlliesFOVFix/dllmain.cpp) is part of AlphaYellowWidescreenFixes. The review
used version **1.1** at commit `99a5f300685bb9a505eea7cf12e7dad3ee61875f`,
dated `2026-09-19T01:08:52Z`. The version identifies the reviewed
material. No release DLL was downloaded, built, installed or run.

The [pinned root license](https://github.com/alphayellow1/AlphaYellowWidescreenFixes/blob/99a5f300685bb9a505eea7cf12e7dad3ee61875f/LICENSE) states MIT terms, copyright 2024 AlphaYellow. The complete
notice was preserved. SafetyHook, spdlog and inipp have separate dependency
terms that were not audited or relicensed here. No third-party software was
incorporated into OpenAllies, and no save, profile or release was changed.
