# Initializing units and buildings from a saved map

The review checked how loaded objects regain their actions, properties,
movement and effects. The original and v14 releases were compared in 162
paired cases, or 324 runs at three precision settings.

## Findings

- The healthy example from Kursk was a neutral building. Damaged objects
  and active construction still required further work.
- Some objects have no required partner or creation effect. These cases can
  finish without testing what happens when a partner or effect is present.
- Earlier action changes can survive a later failure. Eight tests passed
  after a correction to how records share the world version. The version
  advanced from 28 through 29 to 30 across successful records. When a later
  step failed, the earlier change to 29 remained.

Earlier build attempts failed before testing could begin. An independent
review accepted the world version correction. The existing
636-case comparison of the final loading steps remained unchanged.

## Limits

The early tutorial02 kingdom test stopped at a required effect. A later
test still supplied part of the object's initial state. Neither established
that a complete kingdom or military unit could start on a live map.
Movement scheduling, active effects and some city and property updates
still needed separate checks. See [overlap checks](overlaps.md) for the
related work on nearby objects.
