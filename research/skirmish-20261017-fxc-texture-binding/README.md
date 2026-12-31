# Textures for visual effects

17 October 2026

An effect should use the texture from the active game installation. Repeated events should reuse it without changing its settings again. An incomplete load or a texture from a different session must not count as ready.

The checks compared 570 cases in each of the original game and v14, for 1,140 runs. These included 54 cases that stopped before completion. Separate checks covered 96 creation events, 864 events for existing objects and a repeat selection of an earlier effect.

The objective radar test compiled but had not run. Reloading textures already in use, turning off texture reading and displaying the effects in an actual battle remained unverified.
