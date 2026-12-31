# Development 10 · Game settings at startup

The team compared all **231 game variables** with both the original game and v14 at three precision settings. A three-map test changed a live value and checked that the updated value was still available during startup. All three runs and all three repeat checks passed.

The separate comparison covered 42 paired cases, including text, coordinates, changes during a check and interrupted reads. Another 24 runs covered on/off values. All three focused tests passed. Earlier failed attempts were excluded.

This established that the tested settings survived startup. It did not establish that two players would stay in sync during a battle.
