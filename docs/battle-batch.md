# Headless battle checks

Run the same seeded OpenAllies skirmishes after a change, or vary the worker count to check whether scheduling affects the simulation. This tool reads the local game installation. It never launches the renderer or sends recordings anywhere.

From the Rust workspace with `AA_GAME_ROOT` set to the installed game directory, run the following commands. Use fresh output names each time.

```sh
cargo run --locked --release -p aa-play --example battle_batch -- --workers 8 --seeds 0,1,2,3,4,5 --out target/before.json
cargo run --locked --release -p aa-play --example battle_batch -- --workers 4 --seeds 0,1,2,3,4,5 --compare target/before.json --out target/after.json
```

This runs 24 different two-player AI matches across Berlin, Kursk, Moscow and Stalingrad. Each seed selects a pair of nations and controls the simulation and AI random streams. Both players use medium difficulty. Game definitions and maps load once per batch. The default batch uses seeds 1, 2 and 3 and up to eight workers. Set `--workers` between 1 and 16. Use the same data installation, maps, seeds and time limit on both runs.

The default limit is 360 simulated seconds per battle. A battle stops earlier if the simulation declares a winner or draw. The summary distinguishes shots fired and completed matches from runs that simply reached the limit. A run without gunfire provides no evidence about combat. The report includes recruitment, deployment, shot, hit, death, capture and refused-order counts. A refusal may be a normal consequence of the game rules.

The runner checks clock progression and damage values on each update. Every five simulated seconds and at the end, it checks active actors and stockpiles for nonfinite values. It records the existing world digest, random state and cumulative combat counts. The digest covers stockpiles, selected actor fields and formation state. The comparison exits with an error on a failed run, incompatible batch, changed sample, winner or activity summary.

To investigate a flagged match, rerun just that map and seed through the first changed sample. A sample at tick 4,800 means 300 seconds at 16 updates per second.

```sh
cargo run --locked --release -p aa-play --example battle_batch -- --map "(2v2)Berlin" --seeds 2 --seconds 300 --out target/berlin-2.json
```

The first changed sample gives an upper bound on when to investigate. Short-lived differences between samples may disappear. Keep the original report, test the cause in isolation, then repeat the whole batch. Changes can be intentional. Compare with the [recorded game references](../research/fidelity/README.md) separately before drawing conclusions about gameplay parity.
