# Loading saved map objects

A saved map can depend on the order in which its objects become available.
Later objects may refer to earlier ones, so reading every record successfully
does not establish that the map is ready to play.

A survey of tutorial02, Firefight and Berlin checked which records come first.
Tutorial02 has no team record and begins with a kingdom. Firefight and Berlin
reach teams first. The survey identified those records without starting a
battle or initializing the objects.

## What the comparisons covered

| Check | Paired cases | Runs across the original and v14 releases |
| --- | ---: | ---: |
| Adding objects to the world, including repeated entries | 36 | 72 |
| When to check map membership and blocking | 360 | 720 |
| When an object qualifies for detection memory | 1,296 | 2,592 |

Each comparison used three precision settings. Additional tests checked
that failed loads skip initialization, that an earlier change can survive a
later failure, and that a replacement or missing record is handled before
loading continues. The immediate loading tests rejected world versions
earlier than 23.

## What remained open

Placement, terrain, visibility, unit components and kingdom resources still
needed to work together on the same map. The tests did not demonstrate a full
map start, an ordered simulation update, a playable skirmish, a save and reload,
or agreement between multiplayer clients. The case counts cannot predict a
completion date or percentage.

The reference behavior came from the original TimeGate game. No Gamebryo SDK
source was copied. The original game data and released builds were unchanged.
