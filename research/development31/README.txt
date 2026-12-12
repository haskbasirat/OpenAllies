OPENALLIES   /   DEVELOPMENT 31   /   LOCAL WINDOWS x64 TEST BUILD

Play

  Run Start.cmd in this folder. Keep the prepared game, converted
  assets and previous builds in their existing locations.
  Start-Second-Player.cmd opens a separate local profile for LAN.
  Use the same build for both players. Each player selects a nation
  on their own row. For two opponents choose 2 Free For All.

  Keep older builds for their saves. Saved battles replay the commands
  from the beginning, so changed simulation rules can invalidate an
  older save. Make a new save in Development 31 before testing resume.

Berlin

  Try the (2v2)Berlin map with Russia. Select Corps HQ, choose
  Commission, then Infantry Division HQ. Once the truck arrives,
  drive it through the trees to the west or press P to place the HQ.
  Choose a reconnaissance regiment and give it a move order.

  This build changes recruitment, construction, formation changes,
  movement and combat scheduling. It fixes a model-loading deadlock
  encountered during long matches. It also changes night lighting,
  smoke and dust, tree collisions and regrowth, shadows and tooltips.

  The local Berlin comparison is in target\same-map\review.html under
  rust-rebuild. It reads the screenshots in the local test folders.

Known differences

  The original combat recordings still diverge during play. Damage,
  movement, orders and the eventual winner can differ. The replay
  viewer reports mismatches and can continue to the end of the film.
  Tree motion, shadow shape and light blending are approximations.
  Frame rate depends on the scene, display settings and hardware.

  This is a local development build. It requires your existing game
  data. Keep the local runtime, settings and captures private.
