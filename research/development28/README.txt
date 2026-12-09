AXIS & ALLIES RUST - DEVELOPMENT 28 (BEVY) - TEST BUILD
DIAGNOSTIC / UNFINISHED

WHAT THIS IS
The Rust recreation of the original Axis & Allies, drawn with Bevy, using
the original menus, HUD, maps, models, animations, sounds and rules from
your installed game. It follows the original game's code and data closely,
and more of it becomes byte-for-byte identical with each build.

NEW SINCE DEVELOPMENT 27
- Exact native AA.exe selection, hover, placement, and waypoint feedback parity:
  + Building and unit hover decals now use the original ground-slice extent
    computation (0x878790) and oval projection formula (0x44B7F0 / 0x46DD10):
    Corps HQs, Division HQs, cities, and AA bunkers show the full-sized green
    or red FocusedSquare framing the entire footprint, and hovered trucks and
    regiment units show FocusedCircle beneath every living member alongside
    their floating BannerFocus corners (0x455030).
  + Selected buildings no longer display a permanent SelectedSquare box
    (0x4590A9 skips selected_vfx whenever BodyComponent is present, showing
    health and supply bars only), and selected banners show MoraleBar.NIF
    only without green focus corners (0x458ED0; banner_selection_vfx is empty).
  + Drag box selection now matches 0x6406C0 / 0x4D12C0 / 0x4D10A0: deployed,
    unpacking, and packing Division HQs and static building organizations are
    classified as immobile Plain objects (0x20), so box-selecting over troops
    and buildings selects only mobile troops and trucks.
  + Unpacking HQ placement previews now render solid opaque on legal ground
    and solid red on illegal ground (0x693AE0 / 0x693A10) instead of 50%
    transparent.
  + Right-clicking a friendly unit to follow now displays the 3D team-colored
    waving flag (WaypointMoveActor.nif) directly on top of the followed
    unit's banner (0x6252A0 / 0x624F80).
  + Hovering an enemy unit with combat units selected reliably switches to
    the animated attack crosshair cursor, and right-clicking an enemy displays
    the 3D crossed rifles (WaypointAttackActor.nif) above the enemy banner or
    building (with no ground shadow) while flashing the banner and every alive
    enemy soldier in diplomatic red (0x459600).
  + Unselected supply relays that are out of supply now display their
    SupplyStockpileBar (0x4591BD), with health and supply bar offsets using
    the native 0x44C470 ground-extent radius.

NEW SINCE DEVELOPMENT 26
- Performance and frame-rate optimization (shared terrain GPU pipelines,
  32x32 terrain chunks, merged static doodad chunks, 2048 tighter shadow
  cascades, 512x512 30 Hz fog upload, and zero-churn UI/HUD updates).
- Terrain-conforming lit vehicle tracks, night window/spot/headlights,
  contrails, special-op glows, moving team flares, FoW audio/VFX gating,
  building sold/siege/repair/error sounds, and original UI polish across
  HUD, Options, Multiplayer, and World War II strategic mode.

HOW TO PLAY
1. Run Start.cmd.
2. Main menu -> Single Player -> Custom for a battle, Campaign for missions,
   World War II for the strategic game, or Film from the main menu to watch a
   recording.
3. Random Map (map type, size, sides, terrain) or Scenario Map, set the
   players, nations, teams and computer generals, then Launch.
4. Click Continue on the loading screen when it has finished.
5. Left click selects, drag selects several, double click selects the same
   kind; right click moves, follows a friendly unit, or attacks an enemy.
   Select a recruiting building and right click to set its rally point flag;
   recruit with the buttons on the right. Use your general's abilities with
   the buttons on the left. Arrow keys or the screen edges scroll, the mouse
   wheel zooms.
6. To leave a battle: Esc, Abort Mission, Ok.

MULTIPLAYER
- LAN (two PCs on the same network), Direct Address (UDP port 7290), and
  Online via Epic Online Services (Internet button; no port forwarding or Epic
  account needed) are included. See Start-Second-Player.cmd to test two copies
  on one PC.
- Online play needs EOSSDK-Win64-Shipping.dll and the eos folder beside the
  program; they are bundled in this build together with
  EPIC-ONLINE-SERVICES-NOTICE.txt.

WHAT WAS AND WAS NOT TESTED
- Automated verification on this build:
  + Full compile checks with and without the eos feature.
  + Unit and layout test suites across aa-ui, aa-play, and aa-netcode.
  + Berlin 2v2 film parity check verified unchanged at 266/266 checkpoints.
  + Live scripted gameplay runs on original maps verified visually against
    original AA.exe screenshots across hover, selection, box-select, opaque
    unpack preview, follow flag, attack cursor, and crossed-rifle attack
    waypoints.
- Live multiplayer between two separate PCs over a router or the Internet has
  not been tested yet.

STILL MISSING
- The editor, and saved games for battles (Save and Load are grey in the game menu).
- Multiplayer: host migration, the connection-status dialog, and play with the
  original 2004 game.
- Air attacks.
- Exact replays of most films with real fighting.
- Films recorded with a mod can fail to open, and some films from a saved game
  still report Out of Sync at the start.

REQUIREMENTS
- Windows 10 or 11, 64-bit, Vulkan or DirectX 12 graphics driver.
- Your installed original Axis & Allies at <game root> with the
  reconstruction folder beside rust-rebuild, as for earlier builds.
- Keep AxisAlliesBevy.exe, EOSSDK-Win64-Shipping.dll and the assets-cache and eos
  folders together.

Earlier Development builds are preserved unchanged in release\.
