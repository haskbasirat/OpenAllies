# When player assignments are available

17 October 2026

A map can exist before the simulation finishes starting. During that interval the game can read the current players' kingdom assignments, even though the battle view is still being prepared. A missing simulation alone cannot tell us whether the map exists.

All three focused tests passed. They included 48 earlier cases and 12 comparisons of startup timing. They also checked that a world from another session, a replaced world or one that had been closed could not supply current player data.

All 49 networking tests passed before later text and interface changes. The results do not cover those changes, the case where no map exists or a complete mission start.

See [player assignments during kingdom removal](../README.md).
