# Ordering map loads alongside other tasks

17 October 2026

Map loads now take their place in the same queue as other game resources. If setup cannot assign a place, the session keeps the pending request without starting an unassigned job.

An unrelated compilation error blocked the first check. The second build check passed. A separate test checks that the first task in an empty queue receives sequence number zero. Its result was recorded separately.

Attempt 21 predates this change. Attempt 22 was the first map startup to include it. A place in the queue does not establish that the map finished loading.
