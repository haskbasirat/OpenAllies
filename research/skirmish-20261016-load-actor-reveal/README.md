# Revealing units while a map loads

These tests checked what happens when a unit becomes visible, including
when to update detection memory and how a structure or wall affects the
check. The comparison covered 117 reveal cases and 24 structure checks
across three precision settings, with 282 runs in the original and v14
releases.

The recorded map example had no structure reference or wall. Earlier
visibility changes remained in place when a later step could not run.
Missing kingdom information caused an error rather than marking the
object as seen.

Some cases supplied the detection memory result to isolate the order of
events. Others stopped when that information was needed. Walls, units
inside other objects, first-sighting messages and AI notifications still
required separate checks. The results do not establish full visibility
updates or a playable map.
