# Gameplay comparison checklist

Check OpenAllies against a specific version of Axis & Allies (2004). Identify
the reference using [the baseline](BASELINE.txt) and report the results using
[the comparison criteria](parity-plan.md). Use the same game files, scenario,
settings and initial state in both runs. Never modify a player's installation.

## What to check

1. Record the reference version, test case, inputs and conditions. State
   whether you checked an isolated operation, a replay or a live game.
2. Compare simulation timing, rounding, random draws, update order, error
   paths and partial failures where they can affect the result.
3. Save a repeatable test with its inputs, expected result and the first
   mismatch, if any. Keep local game files and captures out of Git.
4. Recheck the smallest failing case, then the complete recording and other
   scenarios that use the same behaviour. A passing case establishes only
   the behaviour exercised by that test.
5. Record the scope, supporting references, environment, untested branches
   and outstanding differences alongside the test. Keep existing identifiers
   and reference addresses so the findings can be checked later.

Never invent defaults, report a missing callback as a success or claim a
match without evidence. Leave unsupported cases explicit and documented.

## Reference material for existing tests

- Current baseline and historical controls are listed in `docs/BASELINE.txt`.
- Existing test examples include `research/phase6-kingdoms/native_teams.py`
  and the reference checks under `research/phase7-restoration/`.
- The earlier interim simulation in `backups/removed-crates-20261014/` is
  archived. Do not revive it or use it as the reference for new tests.

## Emulator (Unicorn 2.1.4) caveats — check your harness

Found by the phase-8 agents; each can silently corrupt an oracle:

- FS base 0: with FS mapped at 0, a null-pointer read of [0..3] returns the
  SEH chain pointer instead of faulting. Make page-0 access fault unless the
  instruction carries the FS prefix (research/phase8-ai/native_machine.py).
- Missing allocator seam: native code falls into the real heap and crashes,
  which then looks like a "native fault". Compare the recorded seam calls
  before accepting any fault.
- x87 transcendental ops (FPATAN, FSIN, FCOS, FYL2X, F2XM1) are computed via
  binary64, and PE is never set from inexact arithmetic: 80-bit results of
  those instructions are not ground truth (research/phase8-tick/emulator-limits.json).
- Signalling NaNs are not quieted by x87 `fld`/`fst` of m32/m64; SSE picks the
  wrong operand when both inputs are different NaNs. Follow hardware behaviour
  in Rust and mark such rows.
- Rewriting code at an address that already executed runs the stale
  cached instructions. Write each stub to a fresh address.

## Precision

The game simulation thread runs at x87 PC53 (Double53); the main/UI thread at
PC24 (research/phase8-tick/fpu-precision.md). Prove at PC24/PC53/PC64 and keep
precision an explicit input. The x87 PE flag is set on every simulation tick.
Exact CRT `pow` (SSE2 path, the path every SSE2 CPU takes) is
`aa_numeric::crt_pow`; reuse it rather than writing another.

Configured-v14 startup qualification (2026-10-17): the actual installed D3D9
wrapper captures show the original main thread executing Grid430290 at PC53
(CW027F), both at entry and its43F124 return, in two separate launches.
Do not choose PC24 just because an operation is reached through a UI callback.
Keep the measured PC53 startup reference explicit; this does not establish the
precision of every later renderer call. See
`research/development10/view-startup-execution-role/findings.json`.

## Limits, 64-bit and threads

- Native fixed-size engine arrays, pools, caps and buffer sizes become growable
  Rust structures. Record each removed cap (address, original value) in your
  findings. Gameplay RULES (for example configured unit caps from v14 settings)
  stay as rules with their original defaults.
- Native pointers become typed IDs/handles. Saved-game and network wire formats
  keep their original 32-bit layouts where compatibility applies.
- The simulation stays deterministic: native update order, a single
  authoritative RNG sequence, float reductions in native order. Parallelise
  only provably order-independent work (pure reads, independent per-actor
  computations merged in native order, asset loading, rendering, audio,
  pathfinding queries whose results are applied in native order).

## Working in parallel (many sessions share this checkout, no git)

- Edit only the files your brief assigns you. For a change in someone else's
  area, message the lead session that started you and describe it.
- `crates/aa-runtime/src/lib.rs` is shared: you may append one `pub mod` line;
  re-read the file immediately before editing.
- Root `Cargo.toml`, `Cargo.lock` and new external dependencies: ask the lead.
- Build only your crates with your own target dir, e.g.
  `CARGO_TARGET_DIR=target/s-<name> cargo test -p <crate> --release --locked --offline -j 4`.
  Never run `cargo test --workspace`.
- Changing aa-rules parsing or definition loading? Afterwards run the
  aa-metagame data export check
  (`cargo test -p aa-metagame --release --locked --offline -- --include-ignored`)
  and the aa-rules real-data tests with AA_GAME_ROOT set, and report changes.
- Never modify original game files, saves or profiles; never overwrite
  `release/`; this folder is not a git repository.
- Report honestly: what is proven by oracles, what is only compiled, what is
  untested.

## Public repository

The repository is public. `python research/check_public.py` scans every tracked
file for what must stay out of it and fails the push when it finds any:

- No instruction listings, raw code bytes, recovered code or generated tool
  labels. Keep the conclusions, addresses and field meanings. Write an address as
  `0x4F3C40`. An idiom of a few instructions in a comment is fine. A pin of a code
  window is an address, a size and a digest.
- No original files, text from them, recordings of the original, or logs that dump
  its rules data. They stay on disk, git-ignored.
- No names of binary analysis tools, no player names from films, no personal paths or
  email. Docs say `<game root>`; code, tests and scripts read `AA_GAME_ROOT`.
