# aa-body

Use this crate to update health, apply damage and start the death sequence.
The world supplies actor relationships, terrain, ownership and scheduling.
`aa-combat` handles weapon and armour calculations before damage reaches
the body.

## Health

- `from_resolved` initializes a body from the actor's resolved maximum health
  and defence after base construction.
- `set_health` clamps the value and returns early if it is unchanged.
  It can request a stance refresh or disabled state, checks four health
  conditions, triggers the first matching effect and reports full recovery.
- `set_health_and_maximum` keeps maximum health at or above 0.0001.
  `update_resolved_maximum` uses the derived value for an actor without a
  kingdom, preserves the binary32 ratio and returns early below one.
- `set_health_from_source` handles linked bodies and directional effects.
  The host resolves the source and derived maximum when requested. The
  direction uses normalized, scaled XY and the unscaled Z difference.
- `heal_plain` notifies the host before adding health and reads world time
  after the setter callbacks. It rejects damage-converting healers.

## Damage, death and rewards

- `damage::deal_damage` propagates damage, applies modifiers, records
  history, subtracts health and invokes component responses in order.
  The world supplies linked bodies, wall and ability effects, modifier
  context, capture eligibility and transfer, and the death queue.
- `check_death` dispatches the death checks. The host owns destruction.
  `dying::start_dying` handles ability lifetime, corpse time, terrain-based
  sinking, decay scheduling and allegiance removal.
- `sink_fraction_f32` takes elapsed time, rot delay and sink duration.
  Progress can exceed 1.
- `credit::credit_kill` checks eligibility and classification, updates
  ordinary and relative statistics, and orders notifications and rewards.
  Connect `credit::World::add_statistic` to `aa-economy`'s
  `Statistics::add_score` so the kingdom has a single statistics owner.
- Bind the actor-value callback to `experience::actor_value` with live
  component data. `experience_amounts` calculates awards for kills,
  captures, routs and engagements. Route awards through `experience::award`
  with current organization and actor data. It rechecks membership and
  experience after leader callbacks.

The host still applies rewards, promotions, effects and resource losses.
It also provides timers, queues, save serialization and actor removal.

## Integration and tests

`Host` callbacks run synchronously and may change the body or environment.
Later steps read updated state. Errors leave earlier health changes and
callback effects in place. **Do not retry a partial operation automatically.**
A notification alone cannot apply the requested change in the game world.

Use finite binary32 values, a positive current maximum and an explicit
`aa_numeric::Precision`. Plain helpers assume no links or attacker. For
linked bodies, supply the source-aware setter or damage callbacks. Missing
services, invalid callback state and unsupported arithmetic return errors.
Pass opaque `u32` IDs through `aa_actors::ActorId::raw()`. The actor registry
validates generations and lifetimes.

The tests include callbacks that mutate state during an operation to check
notification order and subsequent reads. They do not launch the game or
change its files. See `research/phase6-combat/README.txt`,
`research/phase6-credit`, `research/phase6-experience` and
`tests/native_experience_amounts.rs` for coverage. The latter requires the
local fixture `research/phase8-combat/native-experience-amount-fixtures.json`.
