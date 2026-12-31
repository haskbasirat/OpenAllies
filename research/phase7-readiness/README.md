# Routing preparation and computer player readiness

A map can have valid routes before its computer players are ready. This checkpoint separates [saved map connections](../phase7-navigation/) from player startup and the registration of units already on the battlefield.

## Findings

Routing preparation calculates region areas, identifies bottlenecks and marks untested routes as unknown. The configured search depth is **5**. The search stays on the same island and checks whether neighboring regions can still reach one another when a region is excluded.

On startup, the game registers the major kingdoms and starts their computer players before registering eligible units. A later failure can leave the ready flag set. A unit update can also clear it. The game therefore needs both successful startup and a current ready state before allowing route queries. Restarting automatically can repeat earlier work.

## Checks and limits

- Two routing tests compared neighbor order, areas, bottleneck flags and the initial route table. They covered 42 cases across seven graphs at depths −1, 0, 1, 2, 5 and 9, plus Berlin, Crete and Midway.
- Two startup tests covered 17 scenarios, including missing entries, changing unit lists, prior sightings and failures before and after readiness changed.

The startup checks used controlled world responses. Connecting live kingdoms, computer players, special units and sighting records remained separate work, described further in [computer player setup](../phase7-sai/). The checks did not cover later route caching, older maps without saved connections, terrain changes, full battles or save restoration. Original game files, assets, saves and releases remained unchanged.
