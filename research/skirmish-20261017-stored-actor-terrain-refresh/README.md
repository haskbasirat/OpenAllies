# Updating a unit's terrain

17 October 2026

A unit's terrain can come from the map tile it occupies or from its parent unit. This check followed the terrain change and the order in which it reaches regiment members and terrain bonuses.

The comparison covered 186 cases. A separate Kursk check used a saved unit and its recorded position under three arithmetic settings. It verified which terrain the unit received, including a change from city terrain with no active bonuses.

The Kursk check had no units registered on the map. It did not establish that bonuses actually changed, that every regiment member updated or that a mission started. Settlement updates were also unresolved. An earlier survey found no settlement definitions in the supplied game data.
