# Local hosting

## Checkpoint 2

The local session reset, added the first human player, registered the local server and restarted the session clock and synchronization. The accepted settings left the administrative update rate unspecified. The default was 16 updates per second. Empty settings updates and restricted profile changes preserved it. The checks rejected a fabricated legacy entry and missing settings.

- Comparisons across the original and v14 at three precision settings covered 24 fresh starts, 48 clock cases and six registered-default cases.
- Nine focused networking tests and five Windows integration tests passed. A separate replay of the default setting also passed.
- Early attempts had setup and expectation errors. A later run failed to save its evidence. The rerun with an absolute output path passed all five external tests.

The tests used a custom build. Remote peers and backup refresh were still unsupported. Network setup, map and launch options, assigning kingdoms, recording and starting a battle remained outside this checkpoint. The packaged executable was not tested here.
