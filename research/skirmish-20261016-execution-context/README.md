# Which thread handles game loading?

The checks distinguished the main application thread from the background
worker that picks up a load request. Events created during loading need to
know which thread is active to choose the correct clock.

The tests covered thread identity and delivery of load requests in 24
paired cases each, or 48 executions per group. A separate identity check passed,
as did all three Windows worker tests. The Windows tests confirmed that the
two threads had different identities, registration finished before work
began, and startup and task failures were reported and cleaned up.

The reference tests covered three precision settings and stopped as the
load request began. They did not run an entire map load or measure which
precision setting a live worker selects. See the related
[precision notes](../phase8-tick/fpu-precision.md).

The Windows tests covered one job. Repeated jobs, event timestamps and
delivery during a complete map load still needed separate checks.
