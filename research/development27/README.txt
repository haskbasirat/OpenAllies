AXIS & ALLIES RUST - DEVELOPMENT 27 (BEVY) - TEST BUILD
DIAGNOSTIC / UNFINISHED

WHAT THIS IS
The Rust recreation of the original Axis & Allies, drawn with Bevy, using
the original menus, HUD, maps, models, animations, sounds and rules from
your installed game. It closely follows the original game's behavior and data formats,
and more of it becomes byte-for-byte identical with each build.

NEW SINCE DEVELOPMENT 26
- Performance and frame-rate optimization:
  + Collapsed ~1,976 per-material terrain GPU pipelines down to under 10,
    spatially chunked the terrain (32x32 cells), and merged ~8,500 static map
    doodads into ~250 frustum-culled chunks.
  + Tuned directional shadows (2048 map, tighter cascades, live RenderLODShadows
    toggle) and streamlined the terrain/water shader to remove redundant texture
    fetches and duplicate water fog/gamma passes.
  + Eliminated per-frame UI and battle overhead: shared StringTable via Arc,
    removed redundant mid-loop UI layout passes, pooled minimap lines without
    component churn, settled the 3D portrait camera when static, halved fog-of-war
    upload bandwidth (512x512 at 30 Hz), and guarded unchanged actor/banner/water
    and selection updates.
- In-game selection, targeting, and order-feedback parity:
  + Removed the unwanted ground hover circle under trucks and organization units
    (soldiers, tanks, artillery, and HQ trucks highlight their floating banner
    instead, matching the original).
  + Buildings now display tight footprint-aligned FocusedSquare corners on hover
    or target flash and a crisp SelectedSquare frame while selected (including
    deployed Division HQs).
  + Hovering over an enemy unit with combat units selected now switches to the
    original animated red attack crosshair (or bombard / bombard_invalid cursor
    for indirect artillery, and repair / construct for engineers).
  + Right-clicking an enemy unit now directly issues Attack or Bombard orders,
    flashes the targeted enemy banner or building in diplomatic red, plays the
    aggressive attack voice line, and tracks the live target with the red
    waypoint marker.
  + Selecting any recruiting building (including a deployed Division HQ) and
    right-clicking sets its rally point and displays the team-colored waving 3D
    rally point flag (Markers/RecruitRallyPoint.nif) on the battlefield.
  + Move and rally waypoint flags now render in the local player's faction color.
- Audio and visual effects polish:
  + Vehicle tracks and footprints now conform to terrain height with smooth
    normals, cloud shadows, and matched gamma lighting.
  + Restored night window lights, spotlights, headlights, flamethrower and rocket
    projectiles, contrails/streaks (VFXEXTRUSION), special-op enchantment glows,
    rising construction animation, animated rally/construction/deconstruction/
    parachute models, widescreen weather aspect, Fog-of-War VFX culling,
    auto-extinguishing damage flames on repair, and moving team flares.
  + Added Fog-of-War audio gating, neutral relation audio handling, Unit
    Acknowledgement gating, Corps HQ general callouts, expanded command voices,
    win/loss end music, and missing building sounds (sold, under siege, repair
    complete, and error buzz).
- Original UI polish across battle, options, multiplayer, and WW2 campaign:
  + Fixed tooltip click-through, non-interactive tooltip hover, Message Log and
    listbox mouse-wheel scrolling, Windows clipboard copy/cut/paste, and
    click-to-caret editing in text boxes.
  + Wired battle HUD indicators and shortcuts: blinking DisplayPause banner,
    armed/paused/supply button active highlights, UpkeepShortageIcon, collapsible
    floaters, clickable control-group icons and HQ attached regiment slots,
    CommandAll, PortraitButton camera centering, Space/Tab/Esc hotkeys, armed
    minimap orders, SwapRightClickWithAltRightClick, and scaled tooltips.
  + Fixed Options live audio preview, resolution switching, CameraZoomSlider
    bounds, and Cancel/Defaults restoration; fixed multiplayer staging chat,
    MoveHere, AI general swaps, offline Custom Staging buttons, aligned/sortable
    double-click LAN and online server lists, and Random Map object sliders.
  + Polished World War II strategic mode: portrait centering, purchase hover
    tooltips, Tab selection cycling, dialog scroll blocking, edge/target cursors,
    and Esc/Enter popup shortcuts.

NEW SINCE DEVELOPMENT 25
- Two more original recordings matched every checkpoint from start to end:
  (1v1)MountianPass (732 of 732 checkpoints over 12,445 ticks) and Southern Europe
  random map (16 of 16 checkpoints, 274 sampled ticks across all 8 lanes),
  bringing exact full-film matches to 9 of 62 original recordings alongside
  Berlin 2v2 (266/266) and human Berlin (271/271).
- Saved-battle playback matched all 91 sampled ticks across all eight simulation
  lanes on one saved battle and zero supply/production diffs on a late-game save.
- Major checkpoint advances across all four combat films and multiplayer custom
  map transfer with checksum verification.

HOW TO PLAY
1. Run Start.cmd.
2. Main menu -> Single Player -> Custom for a battle, Campaign for missions,
   World War II for the strategic game, or Film from the main menu to watch a
   recording.
3. Random Map (map type, size, sides, terrain) or Scenario Map, set the
   players, nations, teams and computer generals, then Launch.
4. Click Continue on the loading screen when it has finished.
5. Left click selects, drag selects several, double click selects the same
   kind; right click moves, right click an enemy attacks. Select a building
   and right click to set its rally point flag; recruit with the buttons on the
   right. Use your general's abilities with the buttons on the left. Arrow keys
   or the screen edges scroll, the mouse wheel zooms.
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
  + Unit and layout test suites across aa-ui (including screenshot layout checks),
    aa-play, and aa-netcode.
  + Berlin 2v2 film parity check verified unchanged at 266/266 checkpoints.
  + Live scripted gameplay runs on original maps compared side by side against
    original AA.exe screenshots.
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
