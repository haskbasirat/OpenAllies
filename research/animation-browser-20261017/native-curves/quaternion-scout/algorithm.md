# Type 3 rotation curves

The [animation inventory](../../inventory/README.md) identified 26 source assets with this kind of rotation curve. The review covered the original game and the accepted v14 version. It used no SDK source.

A keyframe records an orientation at a particular time. Three settings influence how the motion passes through it. **Tension** changes how tightly the curve approaches a key, **continuity** affects how smoothly the motion changes there, and **bias** shifts the emphasis between the incoming and outgoing motion. The spacing between keys can change the result.

## Playback checks proposed

- Start with a single key and confirm that the pose holds. With two, three and four keys, inspect the first and last poses as well as the transitions.
- Compare evenly spaced keys with unevenly spaced ones. Vary tension, continuity and bias separately.
- Check small turns, rotations around different axes and equivalent representations of the same orientation. Watch for an unexpected reversal or a jump near the midpoint.

## Verification limits

These were proposed checks. The review did not run the animation, verify a player implementation or establish which assets play correctly. Empty clips, repeated timestamps, times outside the clip and invalid numerical values remained open. No conclusion about complete model playback follows from this review.
