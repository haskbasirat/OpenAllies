# Earlier multiplayer checks

17 October 2026 · Historical results

These notes predate the [correction to the order count](../../../README.md). They describe tests of network behavior at that stage of development.

## What the checks found

- A joining player stayed in sync when play continued immediately after the join event. Starting again at the beginning of the same packet produced a different result.
- Only the host's player could authorize a change of game speed. The client compatibility check passed.
- An earlier report said that a negative parameter count caused an error. The checks instead found that the game retained the count and read no entries.
- The original game and v14 handled file transfers differently. The correction for the final transfer block required support at both ends.
- Tests of command delivery covered 300 combinations of units and destinations. OpenAllies detects a circular route where the original game can loop indefinitely.

## Limits

The lobby test ran a host and a client on one computer. It included a connection that dropped and reordered packets. It covered joining after the host had already begun advancing the game. It did not test Internet play or GameSpy.

Correcting the test setup left the results of 96 recorded runs and four additional cases unchanged. Two groups of invalid inputs still produced 17 and six failures in the original game. Readiness, countdowns, player departures and the warning when no human opponents remain still needed checks in a complete session.
