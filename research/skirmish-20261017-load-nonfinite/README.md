# Loading waves with missing direction data

17 October 2026

Firefight attempt 21 loaded 1,121 objects before stopping at a wave whose saved direction was invalid. Its circular footprint does not depend on direction.

OpenAllies can now place a point or circle without replacing unused direction or height values. It still rejects invalid map coordinates and invalid directions for rectangular footprints.

All 30 paired cases passed across 60 runs of the original game and v14. Both focused tests and all 30 spatial tests passed. A complete map load was left for attempt 22. These results cover placement only.
