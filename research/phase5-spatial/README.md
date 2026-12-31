# Phase 5 ground position and terrain queries

The tests checked how an actor's position changes when terrain layers, nearby cells and grid alignment affect a move.

## Findings

- The height query starts at the actor's current horizontal position. The proposed destination is applied afterward.
- The current cell or a neighboring cell can select an additional terrain layer. Only a qualifying center cell receives the local height adjustment. That adjustment uses no random draw.
- Snapping to a half-cell boundary can produce different results on the two axes. With cell size 7.25 and both coordinates at 1.8125, the 53-bit case returned X = 3.625 and Y = 0. Two more cases checked similar differences.
- Some failures occur after the position changes. Repeating the move automatically could apply an earlier change twice.

## Results and limits

All 504 cases across three precision settings compared positions, heights, shape placement and the order of movement notifications. Four Rust tests covered those comparisons, invalid inputs and errors before and after a position change. The `aa-spatial` Clippy check passed with warnings treated as errors. Six selected cases are recorded in `client-samples.json`.

The tests supplied height samples and world responses. They excluded live terrain sampling, updates to occupied tiles, collision handling and rendering. Integration with the movement system still needed to report partial failures correctly. No performance measurement or complete battle test was included.
