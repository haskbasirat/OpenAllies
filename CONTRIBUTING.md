# Contributing to OpenAllies

Thank you for helping. OpenAllies recreates **Axis & Allies (2004)** in Rust, and the goal is a game a player can't tell apart from the original. That goal decides almost everything below.

By taking part you agree to follow the [Code of Conduct](CODE_OF_CONDUCT.md).

## The ground rules

1. **Describe the expected behaviour.** Give the game version, map, starting conditions and orders needed to reproduce the difference.
2. **Show your evidence.** Cite the test case or reference in your pull request. For visual changes, include comparable screenshots when possible.
3. **Keep original files local.** Do not submit game assets, archives, rules, programs, code in any form, memory dumps, traces, recordings or data extracted or converted from the original game. Tests that need these files use your own copy or a local, ignored directory. Run `python research/check_public.py` before every push.
4. **Keep the game playable.** Each change should leave the game building and running. Keep unfinished features behind a switch.

See the [gameplay comparison checklist](docs/NATIVE-PORT-RULES.md) and [test criteria](docs/parity-plan.md).

## Getting set up

You need:

- Windows, macOS or Linux on x64 or ARM64, with a Vulkan, DirectX 12 or Metal driver;
- a recent stable [Rust](https://rustup.rs/) toolchain (Rust 2024 edition);
- your own installed copy of Axis & Allies (2004).

Build and run as described in the [README](README.md#building-and-running). The renderer, `crates/aa-bevy`, is a separate Cargo workspace:

```bash
cargo build --release --manifest-path crates/aa-bevy/Cargo.toml
```

Run the game logic tests with `AA_GAME_ROOT` pointing at your installed game:

```bash
cargo test -p aa-play --release
```

Some tests need locally generated research data that isn't in the repository. Run what you can, and say in your pull request which tests you ran.

## Finding something to work on

- [`research/byte-exact/NEXT-ROUND.md`](research/byte-exact/NEXT-ROUND.md) lists the open items of each part of the game.
- [`research/byte-exact/ROADMAP.md`](research/byte-exact/ROADMAP.md) lists the comparisons planned for each system.
- Issues labelled as differences from the original are a good start: each describes something that should look or behave like the original and doesn't yet.

If you plan a large change, open an issue first so the work isn't duplicated.

## Writing a change

- **Keep the simulation repeatable.** Check the order of updates and random draws. Use the `aa-numeric` crate when floating-point results must match bit for bit.
- **Match the surrounding code.** Keep its naming, comment density and idiom. Keep each file's line endings (LF or CRLF): `git diff --stat` and `git diff --stat --ignore-cr-at-eol` should show the same thing.
- **Test against the original where you can.** Check the same inputs in both games. Include a regression test for the first difference.
- **Say what is left.** Note anything that still has to be compared with the running original.

## Pull requests

- Keep one topic per pull request.
- Describe the expected behaviour and provide a reproducible test case.
- Add screenshots for visible changes, ideally ours next to the original's.
- List the tests you ran.
- Fill in the pull request template's checklist, including the Contributor Agreement.

## Reporting bugs and differences

Use the issue templates:

- **Bug report:** a crash, an error, or something that is broken.
- **Difference from the original:** something that looks, sounds or behaves differently from the original game.

Never attach the original game's files to an issue. Screenshots and short descriptions are fine.

## License

OpenAllies is licensed under the [Mozilla Public License 2.0](LICENSE).

## Contributor Agreement

Every contribution needs the [OpenAllies Contributor Agreement](CLA.md). Please read it before you start work. In short: when your contribution is accepted, the project's owner owns it, and can change the project's license, including to a closed-source license, or sell the project, without asking or paying you. Versions already published stay available under the license they were published with.

A pull request without the agreement won't be merged.
