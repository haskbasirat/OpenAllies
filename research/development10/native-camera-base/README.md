# Development 10 · Initial camera state

The comparison covered the camera’s starting position, orientation and visible area. It included zero and nonzero starting values and 27 points where required data could be unavailable.

The original game and v14 produced **99 paired cases**, or 198 runs across three precision settings. Two focused tests checked those cases, and the combined camera suite passed all 10 tests. The interruption checks confirmed which settings had already taken effect when initialization stopped.

These tests used controlled inputs. They did not cover attaching a camera to a moving object, repeated scene changes, memory exhaustion or display in a playable battle.
