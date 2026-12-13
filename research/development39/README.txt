OPENALLIES   /   DEVELOPMENT 39   /   WINDOWS x64 TEST BUILD
12 December 2026

Install the update

  This update requires your prepared OpenAllies installation, including
  the Expanded 16.1 game, converted models, textures and asset cache.
  It targets game version 1.0.5.16.

  1. Close OpenAllies. Keep older builds for their existing saves.
  2. Extract the ZIP into rust-rebuild\release\Development-39 in your
     prepared game folder. Start.cmd and AxisAlliesBevy.exe go together.
  3. Launch Start.cmd. The first launch may rebuild cached definitions.

  Keep these folders under the prepared game folder.

    reconstruction\release\Expanded-v16.1\game
    reconstruction\assets\original\Data
    reconstruction\assets\converted
    rust-rebuild\assets-cache

Playing

  Use Development 39 on both sides of a LAN match. Start-Second-Player.cmd
  creates a separate profile for local testing. Select your flag and general
  on your own row. A scenario may lock some choices. The update ZIP excludes
  the online services runtime and credentials.

  Press Esc and choose Save during a single-player Custom battle. Resume
  from Single Player > Custom > Saved Game. Keep original .RSG files and
  saves made with previous builds separate.

What changed since Development 38

  Regiments keep replacement leaders when detached members return. Units
  retry blocked routes after the obstacle moves away. Reinforcements start
  at the correct speed. Combat changes cover training, damage, morale,
  guard range, targeting, resupply and death animations. Destroyed buildings
  pay salvage, and their queues refund when the wreck disappears.

  Town blocks, terrain, tree shadows, dust and smoke use updated geometry.
  Selected banners fit the HUD. Truck placement follows the preview rotation.
  Rules menus and minimap loading do less repeated work.

Known limits

  Two Expanded 16.1 Southern Europe recordings match all 191 checkpoints.
  Other recordings can diverge. Some visual effects, terrain, audio, menus,
  campaigns and editor features still differ. Loading can hitch. Multiplayer
  between separate PCs remains unverified.

  See manifest.json for the source commit and file checksums.
