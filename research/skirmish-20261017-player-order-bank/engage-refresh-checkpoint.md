# Refreshing a regiment's targets

17 October 2026 · Development 10

The comparison covered 168 cases in the original game and v14. It checked how regiments reject unsuitable targets and remove targets that are no longer available. Where the same attacker appears more than once, removing it clears only the first matching entry.

The checks also found that if reporting a removal fails, both lists should stay unchanged. A separate earlier study covered 150 cases with simplified target handling.

At this checkpoint OpenAllies could refresh an empty list. Adding targets, ranking them, handling units in a group and updating both sides during a live encounter were still open. No gameplay changes were made during this review.
