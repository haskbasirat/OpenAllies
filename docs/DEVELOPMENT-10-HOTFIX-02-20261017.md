# Development 10 hotfix 2 · 17 October 2026

The Berlin and Firefight startup checks progressed beyond earlier loading errors. The packaged game still stopped before either battle became playable.

| Scenario | Separate startup check |
| --- | --- |
| Berlin | 306.875 seconds |
| Firefight | 130.828 seconds |

The timings came from candidate 2. Candidate 3 used the same test executable, and the timings were not measured again. They only cover startup.

In the packaged game, Firefight retained the current loading attempt after a trip through the menu. Both windows closed without a timeout. These checks did not confirm the first battle frame, controls, troop movement, combat, AI decisions or victory.

## Archived package

- EXE SHA-256: `48ed9a7f9f4f4112f851b87daa4e041004d2dab49ba6813d5e6e31a230148e51` (34702848 bytes).
- ZIP: `AxisAlliesRust-Development-10-Hotfix-02-DIAGNOSTIC.zip` (120423552 bytes).
- ZIP SHA-256: `a8c8221a915208e1622a35c4ec633ac205e9f7724b77e52f1717a37aef2a66d2`.

This preview required a local copy of the game files. For current downloads and setup, see [OpenAllies](../README.md).
