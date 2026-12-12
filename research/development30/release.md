**Windows x64 test update for an existing, prepared OpenAllies installation.** You need your own copy of Axis & Allies (2004), its locally converted assets, and the OpenAllies asset cache. This download contains the Rust client and launchers. It excludes original game files, generated caches, the Epic SDK runtime and account settings.

Download **AxisAllies-Bevy-Development-30-TEST.zip** from Assets below, extract it to `rust-rebuild\release\Development-30` under your prepared game folder, and run **Start.cmd**. Keep the old build for older saves. Both LAN players should use Development 30.

### Changes since Development 28

- The lobby keeps country and general selections during roster updates. Chat and countdown text stay inside the panel.
- LAN setup, film metadata and common interface artwork load in the background.
- Ordering an Infantry HQ restores the Corps HQ buttons and keeps production visible.
- Custom single-player battles support saving and resuming. The editor can paint terrain and save a new scenario map.
- Simulation fixes cover formation pursuit, movement across disconnected terrain, repairs, impact timing and aircraft orders.

### Known limits

The first HQ selection can still hitch. The four combat recordings still diverge before the end. Original .RSG saves, full scenario editing and host migration remain unfinished. LAN testing used two clients on one PC. Internet play requires separately configured Epic Online Services.

[Installation details](https://github.com/haskbasirat/OpenAllies/blob/development-30/research/development30/README.txt) · [Combat comparison results](https://github.com/haskbasirat/OpenAllies/blob/development-30/docs/film-playback.md)
