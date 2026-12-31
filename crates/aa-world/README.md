# aa-world

`aa-world` controls the order of updates, phase changes and queue processing.
The caller provides callbacks that perform the gameplay work.

- `World::step(&mut callbacks)` advances one tick.
- `World::transition(phase, &mut callbacks)` changes the current phase.
- `enqueue_front` and `enqueue_back` add objects to the chosen queue.
- `World::request_removal` handles duplicate removal requests. Deferred
  requests drain newest first. Removal or destruction happens immediately
  in phases 3 and 6, and in phase 0 when the session mode is 3.

See `docs/WORLD-ORDER.txt` for ordering requirements and limitations.
With local test fixtures in place, run `cargo test -p aa-world` to compare
callback order and final states in 12 dispatcher scenarios and 11 removal
scenarios. `tests/removal_request.rs` requires the local fixture
`research/phase8-tick/native-removal-request.json`.
