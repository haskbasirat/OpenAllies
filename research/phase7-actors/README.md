# Ground unit creation and activation

This checkpoint covers how a new ground unit acquires its components, joins its owner and starts scheduled updates. Loading a saved unit is a separate operation. It must preserve the existing identity and health without repeating random choices or scheduling new work.

## Findings

The checks exposed two problems with attached units. The Y rotation was reversed, and the game was reading the parent’s position too early. The corrected placement rotates the horizontal offset first, waits for the owner update, then uses the parent’s current position, facing and elevation.

A unit can begin ordinary movement without a target range. A movement request that needs an absent range fails explicitly. New units also begin without an experience rank until a later step assigns one.

## Coverage

| Check | Recorded coverage |
| --- | ---: |
| Ground component construction | 336 executions |
| New unit initialization | 192 executions |
| Component choice across 31 slots | 39 executions |
| Component requirements | 13 cases |
| Individual component startup | 224 executions |
| State changes and lookup across 42 actor states | 982 executions |
| Structure and settlement attachment | 24 executions |

Movement range checks covered 186 cases in 540 executions. In 177 cases the range was never read. Separate [unit AI checks](../phase7-mind/) maintained by `visual_audit` covered 72 constructor executions and 41 initializers, with two tests.

## Limits

The results cover finite numerical inputs and ground components. They leave open the UI’s response to an owner notification, changes to a unit’s structure during health updates, other unit classes and full settlement behavior. A playable battle also needs ongoing economy, detection, group and unit updates, placement, abilities, combat, orders and saved-state restoration. This checkpoint did not establish save writing, multiplayer or campaign support. Independent review was separate.
