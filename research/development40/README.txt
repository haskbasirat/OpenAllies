OPENALLIES   /   DEVELOPMENT 40   /   WINDOWS x64 TEST BUILD
12 December 2026

Install the update

  This update requires a prepared installation with your own game data
  and converted assets. It targets Expanded 16.1, game version 1.0.5.16.

  1. Close OpenAllies. Keep previous builds for their existing saves.
  2. Under the prepared game folder, extract the ZIP into
     rust-rebuild\release\Development-40.
  3. Run Start.cmd. The first launch may rebuild cached definitions.

  Keep the following folders in place.

    reconstruction\release\Expanded-v16.1\game
    reconstruction\assets\original\Data
    reconstruction\assets\converted
    rust-rebuild\assets-cache

Playing

  Use Development 40 on both sides of a LAN match. Start-Second-Player.cmd
  creates a separate profile for testing on one PC. Choose the flag and
  general on your own row. A scenario may restrict the choices. The ZIP
  excludes the online services runtime and account credentials.

  Press Esc and select Save in a single-player Custom battle. Wait for
  confirmation before closing the game. Resume from Single Player >
  Custom > Saved Game. Original .RSG files and saves made by older
  builds may be incompatible.

Changes since Development 38

  Regiments retain replacement leaders and resume pending moves after
  engagements. Stopped followers recover attack efficiency. Combat
  updates include stance changes, morale, entrenchment, reinforcement
  speed, resupply, death animations and salvage. Units retry blocked
  routes when the obstacle moves away.

  Attached infantry use the regiment's terrain for defense. A pending
  move can wait for the current animation. Regiments refresh formation
  orders when a new leader arrives.

  Tree shadows follow slopes. Parked trailers realign after a sharp
  reversal. Terrain, towns and dust have updated geometry. Windows
  draws HUD numbers using the original font settings. Menu preparation
  and save-file writes now run in the background. The terrain filtering
  setting now takes effect on the battlefield.

Replay checks

  Both supplied Expanded 16.1 Southern Europe recordings match all
  191 checkpoints. A longer Southern Europe recording from Expanded 16
  was replayed against 16.1 and matches all 249 of its checkpoints.
  The comparisons cover those three battles only.

Limits

  Other battles can still diverge. Terrain, particles, menus, campaigns,
  editor features and audio still have differences.
  Initial loading can hitch. Multiplayer testing used local clients.

  See manifest.json for the source commit and individual file checksums.
