# Development 10 · Environment texture alignment

The team checked the position and orientation of a projected texture as the surface moved. The results covered one projection mode, including rotations, translations, very small values and cases where opposing changes nearly canceled each other.

Both focused tests passed. The comparison used **153 paired cases** from 306 runs of the original game and v14 across three precision settings. Each setting covered 20 numerical cases and 31 interruptions in a representative example.

Other projection modes and invalid numbers were outside the comparison. The [first environment update](EFFECT.md) had a separate test.
