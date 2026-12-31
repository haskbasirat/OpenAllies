# Independent review of saved unit and regiment behavior

**2026-10-17**

The reviewer accepted the checks for restoring existing behavior on units
and regiments. The review covered the saved state and the corrected choice
between sleeping and disabling a regiment.

All 903 comparisons matched across 1,806 runs in the original and v14
releases. Sixteen dependent operations were deliberately left outside the
check. A second test with four saved behaviors passed at all three precision
settings. It included 903 comparisons of the steps before completion and
12 calls involving animals from the original game.

The reviewer did **not** repeat the author's separate test of 4,044 states.
Resetting an empty list of states, requesting unsupported state information
or reaching an unavailable effect still produced errors. Military combat,
full map startup and a controllable battle remained unverified.
