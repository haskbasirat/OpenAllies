OPENALLIES   /   DEVELOPMENT 30   /   WINDOWS x64 TEST BUILD
11 December 2026

Install the update

  This ZIP requires a working, prepared OpenAllies installation for
  Axis & Allies (2004). A fresh installation of the original game alone
  still needs the separate local extraction and conversion steps.

  1. Close OpenAllies and leave your previous build in place.
  2. Extract the contents into rust-rebuild\release\Development-30
     inside your prepared game folder. Keep these existing files in place.

       Data.rwd
       reconstruction\assets\original\Data\
       reconstruction\assets\converted\
       reconstruction\native-game\runtime-expanded-v14\
       rust-rebuild\assets-cache\animation\RUSInfantry.rig.json
       rust-rebuild\assets-cache\model-materials.json

  3. Run Start.cmd from the extracted folder. If the window closes,
     use Start.cmd again to read the error message.

  Keep your previous version for older saves. OpenAllies rebuilds a
  saved battle from its orders. Changes to game rules can cause a save
  made with another build to fail verification.

Playing

  LAN and direct address play are available without any online account.
  Use Development 30 on both PCs. On your row, click the flag or arrow
  to pick a nation and use the next dropdown to pick a general. Some
  scenarios lock these choices. For a match against one other player,
  select "2 Free For All" before the other person joins.

  Start-Second-Player.cmd opens an isolated second profile on one PC.
  Epic Online Services requires its own local runtime and settings.
  The public ZIP excludes the SDK library and all account credentials.

  In a single-player Custom battle, press Esc and choose Save. Resume
  from the pause menu or Single Player > Custom > Saved Game. These
  .oab files are separate from the original game's .RSG saves.

  The editor supports terrain painting, sampling, undo and redo. Press
  Enter to save a new map. Scenarios and unit editing remain unfinished.

Changes since Development 28

  LAN setup and recording data load in the background. Ordering an
  Infantry HQ returns to the Corps HQ commands and keeps the order in
  the queue. Lobby chat and countdown messages stay inside their panel.
  Other changes include improved formation pursuit, pathfinding, repairs,
  aircraft orders, campaign recovery and replay diagnostics.

  Full combat parity, native save compatibility and host migration
  remain unfinished. The first HQ selection can still cause a brief hitch.

  Source and license
  https://github.com/haskbasirat/OpenAllies/tree/development-30
  Mozilla Public License 2.0, included in LICENSE.
