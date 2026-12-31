# Development 10 · First environment update

The team checked how an environment texture starts and changes on the first scene update. The test included different starting positions and interruptions during both setup and the first update.

The comparison covered **234 paired cases**, or 468 runs of the original game and v14 across three precision settings. It included nine missing-input cases for each of two starting conditions and 52 interruptions during the update. The first test missed three possible interruption points. After that correction, all four focused tests passed.

The scope was a fresh scene using [the tested texture projection](README.md). Scenes with an existing parent, active animation or additional surface properties still needed separate checks.
