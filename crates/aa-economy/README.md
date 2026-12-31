# aa-economy

This crate manages a kingdom's resource balances, transfers, statistics
and economy updates. The caller schedules each tick, resolves actors and
kingdoms, and handles events and victory checks.

## Set up a kingdom

Pass `Economy::new(Catalog, State, Limits, X87Precision)` the resources in
registry order, the raw and effective capacity, consumption and stockpile
arrays, and the limits for the active rules. The expanded build uses a
provided-resource cap of 100. The v14 stock maximum is 99,999.

Use `F32Bits` to retain binary32 values, including signed zero and subnormals.
A saved `State::consumed` already includes shortage charges. Supply starting
balances and production explicitly. `aa-rules` exposes declarations, list
positions and costs by ID. Check registry order before using these lists,
especially with mods.

## Operations

| API | Behaviour |
| --- | --- |
| `adjust_provider` | Remove old shortage charges, update raw and effective capacity, then apply new charges. |
| `adjust_providers` | Update every row in ascending order, including zero changes. |
| `adjust_consumption` | Rebalance each resource separately in ascending order. |
| `credit_stockpiles` | Add stock and clamp each balance between zero and the maximum. |
| `debit_stockpiles` | Subtract all rows without checking affordability or clamping to zero. |
| `can_afford` | Check stockpiled resources without charging them. |
| `flow_arithmetic` | Convert seconds to minutes, compute gross and net flows, update stockpiles in reverse order and report negative balances. |
| `tick` | Process flows, upkeep shortage events, recruit regeneration, commander experience, victory callbacks and statistics. |
| `transfers` | Handle resource transfers, theft, tribute, faction ability costs and commander experience multipliers. |
| `statistics` | Track scores, production, ten relationship entries and completed construction and upgrades. |
| `supply` | Update supply relays, stockpile drain and recharge, zones and economic production. |
| `kingdom_registry` | Maintain actor membership and recruit items when a kingdom changes. |
| `kingdom_start` | Reset stockpiles, apply credits, call technology grants, check factions and set starting commander experience. |
| `restrictions` | Apply kingdom and team actor and technology restrictions. Keys ignore ASCII case. The last entry wins. |
| `kingdom_load` and `statistics` | Apply economy and statistics state after `aa-mapworld` decodes a save. |
| `world_start` | Promote or reset statistics, track owners and take initial snapshots. |
| `x87::Register` | Provide finite arithmetic and rounding for callers that need intermediate precision. |

Use `tick` for the full economy update. `flow_arithmetic` stops before
bankruptcy ratios, event delivery, attrition, experience and actor effects.
Its shortage snapshots are diagnostics. `suppress_overdrawn` controls the
overdrawn check only. Its wider gameplay meaning is undetermined.

## Precision and limits

Supply `Double53` for simulation updates. The arithmetic also supports
`Single24` and `Extended64` with ties rounded to even. The crate leaves the
process floating-point mode unchanged. A shortage charges stockpiled
resources in registry order at the upkeep resource's cost rates. Combining
charges, skipping zeros or rounding every step to `f32` can change results.

The arithmetic requires finite inputs and finite binary32 results.
Unsupported operations return errors before committing partial arithmetic
state. This guarantee does not cover external callbacks.

## Tests

The full suite requires local test fixtures excluded from Git. Once they
are available, run these commands from the workspace root.

```sh
cargo test -p aa-economy
cargo clippy -p aa-economy --all-targets -- -D warnings
```

The arithmetic checks compare every output array and shortage snapshot
bit for bit across 150 scenarios and 960 operations in three precision modes.
Cases include coupled ammo and oil charges, capacity changes, ordering, two
stock destinations, fractional costs, subnormals, signed zero, double
rounding and a large integer cap. The flow tests substitute two temporary
allocations. Synthetic resource lists exercise additional arrangements
without validating general TGI loading or arbitrary mod registration.

For tick and transfer coverage, see `research/phase8-economy/README.txt`,
`tests/fixtures/native-tick-fixtures.json` and
`tests/fixtures/native-transfer-fixtures.json`.
