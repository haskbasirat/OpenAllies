# Recording synchronization during startup

17 October 2026

Only the running simulation should record synchronization events. Loading resources or handling the interface must not add events to that record.

The first Firefight startup attempt stopped when it tried to determine whether to record an event. Attempt 2 used the running simulation to make that decision. The result of the full map load was still open.

The original game and v14 comparisons covered 60 logging cases and 12 startup checks. The first two comparison runs failed because of problems with the test setup. The third passed. All seven follow-up tests passed, including four Windows checks.

These results cover recording decisions, startup failure and shutdown. They do not measure a full network game or AI behavior.
