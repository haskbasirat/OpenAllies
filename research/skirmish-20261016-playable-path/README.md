# Movement orders and the first playable battle

At this checkpoint the single-player menu opened, but it could not start a
match. The editor opened an asset viewer. Selecting an object or
right-clicking the view did not issue a battlefield order. The map inspection
also stopped before objects were ready to play.

## What the movement tests showed

The tests covered 123 cases at three precision settings, including three
where a request changed while the game was handling it. They used original
U.S. infantry definitions and controlled unit states. The comparison with
v14 did not include starting a separate battle.

A repeated move to the same destination can schedule an update if none is
pending. Six additional checks covered inactive or immobile units, targets
that were no longer valid, a new move that could not start, an updated
position and a failure after a change had already taken effect.

## What remained untested in play

The next test needed a skirmish where a player could select friendly infantry,
order a move, repeat the order without losing the path, and stop the unit.
The unit's visible position and selection area would need to follow it.
Starting a new movement or attack, dealing damage, recruiting units, reaching
victory and keeping multiplayer games in sync remained unverified.

These results describe the client at the time of the review. The number
of isolated movement cases gives no estimate of a completion date.
