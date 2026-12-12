OPENALLIES   /   DEVELOPMENT 38   /   WINDOWS x64 TEST BUILD
12 December 2026

Install the update

  This ZIP updates a prepared OpenAllies installation. It requires your
  own game files, converted models and textures, and local asset cache.
  The reference is Expanded 16.1, game version 1.0.5.16.

  1. Close OpenAllies. Keep older builds for their existing saves.
  2. Extract the ZIP into rust-rebuild\release\Development-38 inside the
     prepared game folder. Start.cmd and AxisAlliesBevy.exe go together.
  3. Run Start.cmd. The launcher selects Expanded 16.1.

  Keep the following folders in place under the prepared game folder.

    reconstruction\release\Expanded-v16.1\game
    reconstruction\assets\original\Data
    reconstruction\assets\converted
    rust-rebuild\assets-cache

Playing

  Use Development 38 on both sides of a LAN match. Start-Second-Player.cmd
  creates a separate local profile for testing on one PC. Choose your flag
  and general on your own row. A scenario can lock the available choices.
  The public ZIP excludes the online services runtime and credentials.

  To save a single-player Custom battle, press Esc and choose Save.
  Reopen it under Single Player > Custom > Saved Game. Original .RSG saves
  and saves from earlier Rust builds may not load correctly.

Changes since Development 30

  The simulation updates movement, collision timing, retreat routing,
  recruitment, targeting, bombardment, morale and visibility. City blocks
  highlight together. The HUD shows recon and equipment properties.
  Rendering changes cover moving smoke, unpacking dust, tree movement,
  ground shadows, water and loading the battlefield in smaller batches.

Known limits

  This is a development build. Long battles can diverge from the original.
  Visual effects, terrain, audio, campaigns and the editor are incomplete.
  Loading can still hitch. Multiplayer between separate PCs is unverified.

  The source commit and file digests are recorded in manifest.json.
