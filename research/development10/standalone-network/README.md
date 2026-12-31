# Development 10 · Starting offline

This check covered a fresh offline start before the player chose an emblem. The expected behavior was to keep an existing online account intact and reject a second attempt to choose a connection mode.

The reference set covered **126 cases** across the original game and v14 at three precision settings. It included partial starts, timer settings, unusual values and an existing online session. The recorded game defaults were supported. Some custom timing values and overrides remained outside the test.

A separate test run was blocked by an unfinished emblem check. The team did not count that run as a pass. This checkpoint did not test Internet sign-in, lobby connections or a multiplayer match.
