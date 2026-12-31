# Loading a unit after its owner was removed

17 October 2026

In Firefight attempt 10, setup removed an unused kingdom. The next unit loaded, but a later unit still referred to that kingdom and stopped the entire map load.

The correction skips the affected unit, clears its partial registration and leaves the kingdom removed. Other load errors still stop the load.

The checks covered 54 ownership cases and six cancellation cases in the original game and v14. Both follow-up tests passed after a test compilation error was corrected. They verified that the next unit could register normally. A complete map load and battle start remained unverified.
