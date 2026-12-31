# Phase 5 terrain height sampling

The tests compared nearest-point and interpolated heights on supplied grids. They covered **245 cases at each of three precision settings**, for 735 runs. These included 100 repeatable fractional grids, points close to boundaries, negative coordinates, and grids with a single row, column or cell.

## Findings

- Nearest-point sampling selects one value and keeps the result inside the grid.
- Interpolation can use one sample, a two-sample average or four weighted samples. The choice depends on the signed distance within the cell. Negative coordinates and values near 0.0001 matter.
- At an edge, a missing neighbor uses the base height. A missing diagonal also uses the base height, even when one neighboring cell is present.
- Extreme cases included tiny and negative cell sizes. These were numerical tests. They do not show that a game map uses negative cell sizes.

Two Rust tests checked the sampled results, including their rounded values, and error handling for invalid grids and arithmetic. This phase did not check how a map supplies its height grid, how terrain layers combine, or how sampling affects live movement, collision or pathfinding.
