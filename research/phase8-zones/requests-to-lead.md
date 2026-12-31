# Supply, visibility and fog of war

The zone component built independently with the locked dependencies. The review identified two points that affect how it works with the rest of a battle.

## Findings

Water, route and zone searches share information about the map. A zone search uses information that a previous search can leave on its starting tile. The integration plan assigns that shared information to the map’s spatial system.

The restoration inventory grouped **370 records** under detection history. The movement work showed that this step refreshes which objects overlap. Updating what a player remembers seeing is a separate operation. Correcting the distinction still leaves the restoration system responsible for requesting the overlap update.

## Remaining work

- **Movement and visibility.** Moving a unit must update its nine zone slots and the affected tiles. Each kingdom needs separate records for explored and currently visible areas. Changes in alliances must update which information allies share.
- **Supply and combat.** Movement, recovery and construction need the relevant friendly supply and enemy control checks. Combat must update zones on engagement and remove them on death. Detection range must reflect active modifiers.
- **Triggers, AI and display.** Fog restoration, sightings, region counts and the map overlay need the same live information. That includes occupied tiles, obstacles, nearby actors and sources of enemy contact.

These were integration requirements at this checkpoint. A successful standalone build did not establish live visibility or supply behavior.
