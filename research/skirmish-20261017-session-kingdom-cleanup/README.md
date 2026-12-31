# Player assignments when a kingdom is removed

17 October 2026

Before a match starts, removing a kingdom requires checking which players still point to it. A roster containing only unassigned players or players from other kingdoms should remain unchanged.

The comparison covered 54 cases in the original game and v14. Of those, 24 had no matching player. In 24 more, the check stopped at the first player whose assignment needed to change. The six cases without a world were outside the scope of this check.

A separate set of 24 cases established that players start without a kingdom. The checks did not establish that a matching assignment could be cleared successfully. See [when a world is available](world-presence/README.md) for the related startup checks.
