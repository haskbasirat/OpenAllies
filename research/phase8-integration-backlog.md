# Phase 8 integration priorities

**2026-10-16 · After Development 08**

The agreed order was skirmish, multiplayer, then campaign. The first target was `DeveloperMaps/(3v3)Firefight.RMP`. Its saved data restored cleanly, but the game still needed to replace placeholders with starting units, start the world, process orders and combat, run the AI and determine a winner. Development 08 was to remain unchanged.

This is a historical summary of the [skirmish milestones](../docs/SKIRMISH-MILESTONES-20261016.txt) and the individual teams’ findings. It records remaining work at the time of the review.

## Findings and decisions

- **Simulation timing, corrected 2026-10-14.** The [precision review](phase8-tick/fpu-precision.md) distinguished simulation calculations from display calculations. Direct confirmation during a live session remained open, as did the settings used by campaign and strategic AI updates.
- **Computer players.** The host makes strategic decisions using a separate random sequence. Other players receive the resulting orders. Individual units and regiments need the same world state and random sequence across players.
- **Routing and visibility.** Route and zone searches must use a consistent map state and apply results in order. The zone review covered 189 functions. The movement adapter for short routes compiled and passed unit tests. Maps still needed shared search state for routes, water and zones.
- **Map loading.** The conversion work covered classes 2 and 9. The placement correction applied to a group of 7,879 records. Class 3 and the full sequence from restoration to a running world still needed integration. The data review also covered carrier and trigger definitions, commander experience limits, individual recruits and terrain speed limits.
- **Compatibility, deferred 2026-10-15.** The 32,768 live-object limit remained in place to preserve existing save and network formats. Raising it needs a versioned format that still loads older maps and saves. The separate 65,536-entry map section index also needed room to grow.

## Work remaining for a complete skirmish

| Area | Required behavior |
| --- | --- |
| [Restoration](phase8-restoration/requests-to-lead.md) and [saved components](phase8-saved-components/requests-to-lead.md) | Finish [map conversion](phase8-conversion/requests-to-lead.md), restore group membership, complete unit setup and start the economy in the correct order. |
| [Simulation](phase8-tick/requests-to-lead.md) and [orders](phase8-orders/requests-to-lead.md) | Connect client frames, scheduled updates, network orders, speed controls, timing reports and victory checks. |
| [Movement](phase8-movement/requests-to-lead.md) and [AI](phase8-ai/requests-to-lead.md) | Use live terrain, formation speed, collisions and aircraft movement. Complete route caching, map analysis, retreat and strategic goal updates. |
| [Economy](phase8-economy/requests-to-lead.md) and [combat](phase8-combat/requests-to-lead.md) | Keep commander experience and statistics consistent. Apply refunds, construction, upgrades, ownership changes, siege effects, special abilities, transport, regeneration and removal. |
| [Zones](phase8-zones/requests-to-lead.md) and [relations](phase8-metagame/requests-to-lead.md) | Update supply, detection, remembered sightings and fog after movement or alliance changes. Complete special visibility modes and map overlays. |
| [Triggers](phase8-triggers/requests-to-lead.md) and [interface](phase8-ui/requests-to-lead.md) | Load localized map text. Connect game actions, heroes, camera, audio and effects to the battle and display live resources, orders, messages and staging details. |

The review also left open which game objects require scheduled updates, who handles world startup and timing notifications, and how to consolidate shared numerical utilities. Completing one area alone did not establish a playable match.
