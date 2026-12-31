# Map triggers and localized text

The trigger system recognized all 115 registered trigger element types. The main remaining task was connecting them to a running battle. Recognizing an action does not establish that its effect reaches the player.

## Checks and findings

- **Round 2.** The map tests used the saved trigger and text sections directly. After the map-loading dependency was removed, the locked build, tests and Clippy passed. Temporary compilation failures in navigation and rules interrupted some runs.
- **Morale.** The 128 cases for action 37 checked zero values, unit and group selection and the warning path. Applying the actual morale change still required the combat system.
- **Text.** The loader resolves map strings in the selected language. The round 3 checks confirmed how the default C locale handles extended characters. No inspected original map needed the global fallback. A missing map key still returns an error.
- **Numerical limits.** Action 68 rejects values within `2^-40` of a single-precision rounding boundary where accuracy could not be confirmed. The checks excluded signaling NaNs. The element, formatting and map-string cases produced unchanged results on rerun.
- **Round 3.** The checks covered capture notifications and text values shared across successive actions. This allowed random hero selection for option 28 in actions 35, 48 and 49. Live selection still needs the game’s random number source and each kingdom’s available heroes.

## Remaining work

Map loading must supply both the triggers and localized strings with the game language. Battles still need to deliver commands, selection changes, hero and resource updates, abilities, captures, transport, placement and teleports. The [integration backlog](../phase8-integration-backlog.md) also tracks AI profiles, speed, lighting, music, sound, visual effects, camera controls, banners and fog of war.
