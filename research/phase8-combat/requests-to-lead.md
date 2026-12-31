# Phase 8 combat and special operations

## Commander experience and ownership changes

Rounds 2 and 3 on 2026-10-14 covered how ability costs and economy updates share the commander's experience balance. The project lead updated the two restoration checks for a balance of 17. The faction sets the maximum experience. Loading that limit during restoration still needed confirmation. Economy updates reject a missing limit.

The combat team checked capture attempts and identified the ownership changes needed for recruitment, resource use and statistics. The economy team owns the shared score and kill-credit records. The world handles removals. The review left live coordination of ownership changes, morale, targeting, regeneration and death notifications open.

## Ability definitions

In round 4 on 2026-10-15, the ability loader processed 363 actors from the base data and v14 catalog without errors. Actors can have multiple effects.

| Effect | Count |
| --- | ---: |
| Main damage | 327 |
| Morale loss | 96 |
| Healing | 12 |
| Enchantment | 11 |
| Additional damage | 7 |

No shipped actor ability used summons. The enchantment data left several modifier types and nonempty property requirements untested. Visual-effect validation covered only the supported creation effects.

## Special operations and modifiers

Rounds 5 and 6 on 2026-10-15 resolved ability definitions for all 24 factions. Required-property parsing and visual-effect lookup were corrected. The economy update now reads the production modifier table. The review identified which tables periodic effects and ability checks should use.

Full in-game execution remained incomplete. Summons still needed coordination with object creation, transport, orders and AI. Messages, tooltips, reverse abilities and some property updates also needed integration. Mods referencing properties registered later can behave differently from the shipped data.
