# Development 10 · Expiring unit references

The tests checked when a unit should stop tracking another unit. A reference expired at its exact deadline. Removing a unit or replacing it with a new one also affected which references survived.

The original game and v14 were compared in **459 paired expiry cases** across three precision settings. Cases included missing targets, duplicates, consecutive removals and interruptions partway through cleanup. Another 30 paired cases checked the order of saved entries when a list already contained items.

These were reference results only. The Development 10 package remained unchanged. The tests did not cover loading a complete saved battle or tracking units through a match.
