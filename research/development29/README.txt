OPENALLIES   /   DEVELOPMENT 29   /   WINDOWS x64 TEST BUILD
11 December 2026

Start
  Run Start.cmd in this folder. Keep the folder inside rust-rebuild\release.
  The game reads the original installed data, reconstruction folder, and
  existing assets-cache. Development 28 is unchanged. Online play uses the
  previous local EOS settings when no other configuration is supplied.

Play on a LAN
  Use Development 29 on every PC. Choose Multiplayer, LAN, then Create.
  For head-to-head play select "2 Free For All" before the other player joins.
  The default 4v4 layout can put both players on the same team.
  Join from the server list or use Join Direct with the host's LAN address.
  Click the flag or its arrow on your row to choose a country, then use the
  next dropdown to choose a general. Some scenarios lock countries.
  Guests click Ready. The host clicks Launch. Loading continues automatically
  once both players are ready. Press Enter in battle to chat.
  Use Start-Second-Player.cmd for a second profile on this same PC.
  Team chat and map signals are filtered by the clients. Avoid private data.

Save a custom battle
  During a single-player Custom battle, press Esc and choose Save.
  Load from that menu or from Single Player, Custom, Saved Game.
  Local .oab files live in %APPDATA%\AxisAlliesRust\data\Battles.
  Restoring a long battle can take time. The game rebuilds the simulation
  from its opening settings and inputs, then checks it before switching.
  Keep the game build, rules and map used for the save. These files are
  separate from the original game's .RSG saves. Campaign battles and LAN
  battles use their own flows and cannot be saved this way.

Edit terrain
  Open Editor on the main menu. Select a scenario, then a terrain swatch.
  Left drag to paint, right click to sample, scroll over the map to zoom.
  Use circle or square brushes, Undo and Redo. Enter saves a new .RMP map
  under %APPDATA%\AxisAlliesRust\data\Maps. Open it in Custom, Scenario Map.
  Existing files are preserved. Heights, water, actors, mission triggers and
  other scenario editing tools are unfinished.

Other changes
  Ordering an Infantry HQ returns immediately to the Corps HQ buttons.
  The production queue stays visible. The LAN log aligns notices, chat and
  countdown icons inside the frame. Control groups, modified double-click
  selection and cancellation of targeted commands have also been corrected.
  Choose All or Team for lobby chat. Private whispers are disabled.
  Airfield orders and AI use the simulation's existing aircraft logic.
  Strategic campaigns recover from failed battle loads. LAN supports more
  lobby changes, connection status, public and team chat and location flares.
  Two cinematic music tracks now resolve to the installed filenames.
  Replay fixes cover HQ morale, recruitment positions and speed, formation
  changes, city recovery, airborne arrivals and stance-specific timing.
  Comrades matches 335 of 951 checkpoints and Berlin combat matches 277
  of 1,187. Farmhouses matches 250 of 1,818 and Kursk 282 of 1,318.
  Pathfinding, pursuit, repair timing and impact positions now follow
  more of the behavior in the recorded matches.

Performance
  Frame rate is uncapped by default. Setting AA_BEVY_VSYNC enables VSync.
  LAN preparation can continue while you use the menu. The game also
  prepares recording data, button images and portraits in the background.
  Use the same updated executable on both LAN clients. The simulation
  rules have changed, so earlier saves may fail the verification check.

Known limits
  Exact replay of all original recordings, full air combat, host migration,
  multiplayer launches with the 2004 client, and full editor and original
  battle-save compatibility remain unfinished. LAN testing used separate
  processes on one PC. Two physical PCs and Internet play remain unverified.
