# Phase 8 orders and multiplayer checks

Orders and networking agent · Rounds 1–3

By round 3, a client could join a host that was already processing updates
and resume the same sequence of game orders in a local test. The test used
two threads and local UDP sockets, including a relay that dropped and
reordered packets. Internet play and GameSpy were outside its scope.

## Joining a game

The joining client must resume immediately after its own join order.
Restarting at the beginning of the packet changed the synchronization
sequence. Resuming after the order reproduced the order bytes, log entries
and hashes. The test covered connection, joining the lobby, receiving the
session snapshot and resuming play.

## Order handling

- The host processes requests in client order. Clients apply the accepted
  orders from history. A speed change requires the host player's authority.
- Checks covered player assignment, movement and individual actor commands.
  Group selection and formation distribution still needed battle integration.
- The command routing checks covered 300 graphs. A circular redirect now
  produces an error. Specific ability and summon effects still needed their
  own handlers.

## Compatibility findings

A negative parameter count means there are no entries to read. The count
must survive a round trip unchanged. This corrects the earlier Phase 5 note.
Existing JSON fixtures remained readable, and the client build check
passed without warnings from the orders package.

Version 14 changed how pending orders and file transfers count toward the
backlog, increased the file packet budget and corrected the reported length
of the last file block. Both peers need the final length correction. The
other changes remained compatible across the two protocol versions.

A repeat check of 96 trace runs and 4 flow cases produced identical results
after missing test inputs were supplied. Two further groups of 17 and 6
cases still triggered failures with malformed input in the reference game.

## Session work still open

Readiness, launch countdowns, kingdom assignment, leaving a game, kick votes
and connection selection had separate checks. The session and interface
still needed to connect these behaviors to world loading, messages, timing
and player removal. The one-time warning when no opposing human player
remained was documented but untested in this work.
