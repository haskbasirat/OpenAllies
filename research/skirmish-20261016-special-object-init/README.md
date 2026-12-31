# Restoring map areas, cameras and dynamic scenery

These tests checked how saved areas, cameras and scenery begin updating
when a map loads. They covered visibility, update timing, random delays
and cancellation of pending updates for breakable scenery.

| Check | Cases | Runs across the original and v14 releases |
| --- | ---: | ---: |
| Starting state and visibility rules | 231 | 456 |
| Final setup and scheduled updates | 126 pairs | 252 |

The tests used three precision settings. Earlier changes, random draws and
scheduled updates could survive a later failure. Missing definitions,
unavailable scheduling and inconsistent precision settings produced errors.

The map tested used world version 27. It did not exercise the older area
scheduling rules used before version 22. Some setup steps were supplied by
the tests, which also assumed successful allocation. The results do not
establish that an entire map loaded or a battle was playable.
