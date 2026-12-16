OPENALLIES   /   DEVELOPMENT 42   /   WINDOWS x64 TEST BUILD
15 December 2026

Run Start.cmd from this folder. This update requires your existing prepared
Expanded 16.1 installation and the converted game assets. If installing the
ZIP, extract it under rust-rebuild\release\Development-42.

Keep the following folders in place.

  reconstruction\release\Expanded-v16.1\game
  reconstruction\assets\original\Data
  reconstruction\assets\converted
  rust-rebuild\assets-cache

Use the same development build for every player in a LAN game.
Start-Second-Player.cmd opens a separate profile on this computer.
The ZIP excludes the online runtime, account details and game assets.

WHAT IS NEW IN DEVELOPMENT 42
- Simulation & combat replay parity:
  + Weapon enchantment effects and paralyze/stun modifiers (such as anti-tank
    stun rockets) now gate movement, combat, and unit minds and wake units
    cleanly on expiry.
  + Group order completion wakeups, airborne transport HQ attachment
    reservation and transfer across pack/unpack and drops, heal stance/speed
    refreshes, and org-attached command promotion advance long combat replays
    (Comrades 395 -> 421/951 checkpoints, +442 ticks; Berlin combat
    356 -> 363/1,187 checkpoints, +119 ticks / +12,152 production ticks) while
    keeping all three Expanded 16.1 traces and Berlin 2v2 (266/266) exact.
- Visual, portrait, menu & FPS fidelity (Expanded 16.1):
  + Fixed-function non-sRGB texture sampling and shipped DDS mipmaps remove
    washed-out highlights on roofs, units, and ground shadows across all 8
    paired battle scenes.
  + Biome-aware portrait textures remove winter snow overlays from
    Mediterranean soldier portraits, disable tone-mapping washout on 3D
    portraits, and apply kingdom team trim to vehicle portraits.
  + Captured cities (such as Agrinion) now update their town hall flag and
    roof trim to the capturing kingdom's team color.
  + Scenario map list spacing, floored glyph clipping across menus, and
    simulation-clock replay toast expiration are fixed (Scenario maps list
    difference down 99.2%; Custom staging roster exact at 0.00 MAE).
  + Larger terrain and static doodad chunks plus shared directory-listing
    caches and preloaded menu/HUD icons raise battle frame rate from 253.5
    to 265-278 FPS (1600x900, VSync off) while cutting worst frame spikes from
    27.1 ms to 13.8-17.3 ms and Lobby entry clicks from 34.6 ms to 6.6 ms.
- Scenario Editor terrain sculpting, water & actor editing:
  + Added full terrain height sculpting (Raise, Lower, Create Plateau, Smooth,
    and Add Noise) with circle/square brushes, slope falloff, water protection,
    and a live chunked hillshaded viewport (Shaded, Height, and Water views).
  + Added Water layer editing (adjusting connected water surface levels with
    shoreline slopes, sculpting waterbed depth, and painting/draining water).
  + Added Actors layer editing (moving start locations with paired HQ
    placeholders, rotating, cloning static props, deleting safe props, and
    ground-snapping elevations on .RMP save) with unified multi-layer Undo/Redo.

This is a development snapshot. Some long recordings can still diverge during
playback or need the original saved game. Keep earlier builds for their
existing saves.

See manifest.json for the source revision and file checksums.
