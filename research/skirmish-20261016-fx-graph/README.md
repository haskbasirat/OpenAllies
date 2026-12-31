# Visual effects when an object appears

These tests covered how an object's creation can request a visual effect.
They checked the order of immediate and ordinary effects, repeated requests,
target selection, health limits, attachment positions and the handling of
unsupported cutscene requests. Both the original and v14 releases were
checked at three precision settings.

Repeated entries can request distinct effects. If a later request fails,
earlier accepted entries can remain. An empty or muted request stops before
creating an event. Otherwise, the event records the creator, target and
positions. Its timestamp depends on which thread is active.

## Limits

The checks covered creation events and finite input values. Some source
lookups were supplied by the tests. Other event types, sound, equipment
and additional visual effects remained unsupported. The source survey
recorded those stops alongside successful cases.

Creating an event does not show that the effect reached the screen.
Delivery, live timing, model and audio playback, full battles and
multiplayer still required separate tests.
