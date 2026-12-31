# Settings for a selected map

The host kept the original map header, current session settings and selected map settings separate. The selected map received the current parameters and rules while retaining its dimensions, biome, weather and seed. Renaming it left the original header and session settings unchanged. Missing source values or required localized text produced an error.

## Results

- The original and v14 comparisons covered 18 settings-copy cases and 48 cases checking which map received the settings, each set spanning three precision settings. The checks excluded memory allocation failures and changes made during another update.
- Two focused tests and a test using tutorial02, Firefight and Berlin passed. The first two builds failed during compilation and provided no runtime results.
- A Windows test through local hosting and map selection passed.

This checkpoint preceded player refresh and later changes to how parameter edits are tracked. It did not validate those changes or a complete battle. No original assets, executable, profiles or releases were modified.
