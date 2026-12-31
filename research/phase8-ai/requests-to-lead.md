# Phase 8 computer-player checks

The project lead kept strategic AI in `aa-mind`. The agreed design runs it on the host, gives it a separate random stream and sends its orders to the simulation.

## Checks completed

- **Retreat decisions.** The trigonometry team supplied the angle calculation. All 522 recorded calls matched at 32-bit precision. At 64-bit precision, results stayed within two units in the last place.
- **Regiment restoration.** The AI response to a member joining an organization passed 200 cases. Full restoration still needed to call that behavior with the current members and arrivals.
- **Travel estimates.** Round 3 used route costs from the movement team's shared route cache. Map analysis used its own region model.
- **Planning data.** The AI team added the planning data reader and goal-state conversion. The conversion covers only unlinked rosters. The project lead added the rules dependency and resolved a runtime build failure.

## Remaining integration

Travel estimates still needed a persistent route cache that resets when planning restarts and clears when the map changes. Map analysis needed terrain, neighboring regions, player data, actor lists, combat values, speed and ownership from the live world.

The review also left movement, placement, zone queries, engagement, pursuit and organization state open. Profile references for technology priorities, filters, templates and recruitment still needed resolution. The definitions team had yet to confirm object categories and property ordering. These checks establish individual behaviors, leaving full-match decision consistency unverified.
