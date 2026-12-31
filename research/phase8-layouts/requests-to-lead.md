# Phase 8 organization layouts

## What matched

All 192 shipped organization definitions matched the catalog's default layout IDs and parameters. The checks on operational range and direction gave identical results at 24-, 53- and 64-bit precision. Very small synthetic values differed at 24 bits. The precision active during data loading remained uncertain.

Across 80 maps, all 1,082 saved organization records referenced known layouts. Their parameter counts matched the layout definitions.

## Records needing review

The review of the saved-component team's data found 143 records in 29 maps that refer to actor definitions missing from v14. These included eight in `axis06_kursk`, seven in `allies04_kursk` and six per affected `*_ART` map. Some bunker and tank names appear only in commented-out translations.

Two of those records in `cutscene_short_02` also saved six slots for a seven-slot `regiment_jpn_tankette` layout. A slot count is separate from the parameter count. It remained unclear whether the game skips or converts these records earlier, or handles the missing definitions during loading. The 143 records therefore do not establish 143 restoration failures.

## Other limits

- A value beginning with `//` becomes empty in the Rust parser. The reference parser keeps the value. No shipped file used this form.
- The layout and definitions teams still needed consistent property lookups and error handling across catalogs.
- Detailed modifiers, icons, effects and requirements for formation properties, group formation positions and some organization restoration steps remained outside these checks.

No original game file, dependency manifest or lockfile changed.
