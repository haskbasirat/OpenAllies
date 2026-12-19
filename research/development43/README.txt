OPENALLIES   /   DEVELOPMENT 43   /   WINDOWS x64

What is new in Development 43
-----------------------------
- Cross-platform OpenAllies launcher (OpenAllies.exe) with a guided first-run Setup
  wizard that detects your Axis & Allies / Expanded 16.1 installation, extracts and
  converts assets in parallel, generates rig and material metadata, and configures
  display, audio, and online settings without command-line scripts.
- Signed auto-updater and working in-game Main Menu Update button: verifies signed
  Release feeds with RSA-3072 PKCS#1 v1.5 SHA-256 signatures, downloads verified
  archives over HTTPS, and performs atomic self-replacement with automatic rollback.
- Full Scenario Editor Triggers & Named Areas support: edit triggers, events,
  conditions, effects, typed parameters, named areas, and localized map strings
  with unified Undo/Redo and clean .RMP save and reload.
- Visual and terrain fixes: ground-pad draping and terrain flattening under
  buildings, shadow hulls, corrected projected decal orientation, mode-0 division
  badges, sharper minimap rendering, and sky cloud blending.
- Major frame-rate optimization: batched dynamic uniforms and coalesced 2D UI draw
  quads reaching 426 FPS average at 1600x900 in battle benchmarks (2.18 ms median
  frame time, up from 265-278 FPS in Development 42).
- Expanded gameplay and film parity: exact playback on Comrades2v2_0 (951/951
  checkpoints) and expanded combat parity checkpoints across long battle traces,
  while preserving 134/134 and 249/249 control replay accuracy.
- Cross-platform release packaging and build foundation for Windows (x64 & ARM64),
  macOS, and Linux.

How to install and run
----------------------
1. Extract this archive into your OpenAllies folder (for example alongside your
   prepared Axis & Allies / Expanded 16.1 installation, or run Setup inside
   OpenAllies.exe to prepare game data automatically).
2. Double-click OpenAllies.exe to open the launcher, finish first-run setup if
   needed, check for updates, adjust settings, and launch the game.
   You can also run Start.cmd to launch AxisAlliesBevy.exe directly.
3. For local two-player testing on one PC, run Start-Second-Player.cmd to open
   a second isolated profile.

Notes
-----
- All players in a multiplayer match must use the same OpenAllies development build.
- This public archive excludes original game assets, the Epic Online Services
  runtime, and account credentials.
- See manifest.json for source revision and SHA-256 checksums, and LICENSE for
  licensing terms.
