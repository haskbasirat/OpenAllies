# Development 10 hotfix 1 · 17 October 2026

Players reported that Berlin stopped responding at **Loading Resources**. In the earlier build the interface did not respond to a screenshot or quit request during a 25-second test.

| Scenario | Observed after the update |
| --- | --- |
| Fall of Berlin | The interface responded throughout the 155-second observation. The battle was still loading. Closing the application took about 30 more seconds. |
| Firefight | The menu opened and returned to the same loading attempt. A startup error appeared by 125 seconds and was still visible at 220 seconds. |

All eight command-line checks, 55 mechanics checks and 24 world checks passed. The inventory covered 80 maps, 225,851 placements and 1,847 models. All 2,386 Firefight records loaded.

These checks showed that the interface remained responsive. Neither scenario reached a playable battle.

## Archived package

- EXE SHA-256: `1f56354262a16e32904fb251e0e2a5ce20b2b18821cd6b5a2e7937094052ea6a` (34698752 bytes).
- ZIP: `AxisAlliesRust-Development-10-Hotfix-01-DIAGNOSTIC.zip` (110792454 bytes).
- ZIP SHA-256: `57a91f5942831808d427f95550274f1a38392082e67e82eb7ef1d01165c86c07`.

This preview required a local copy of the game files. For current downloads and setup, see [OpenAllies](../README.md).
