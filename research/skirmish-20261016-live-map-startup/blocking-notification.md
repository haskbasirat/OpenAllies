# Notifying objects when a space is blocked

The tests checked when placing an object should prompt nearby units and
kingdoms to update their lists of overlapping objects. Areas, cameras and
scenery do not receive the same update. The object that caused the check
is excluded from its own search.

All 54 paired cases matched the saved results across the original and v14
releases, for 108 runs at three precision settings. An earlier report
overcounted one operation. Correcting that count did not change the results.

Five additional tests passed. A case using two tutorial kingdoms confirmed
that a deliberately introduced error left prior changes on both objects.
The test also rejected a duplicate identity and confirmed that temporary
access ended after the check.

## Limits

The comparisons supplied the nearby objects. A separate search used only the
object itself and controlled its activity settings. Neither test established
how several units collide on a live map. A separate review found no issue
with the update order, but did not repeat the runs. The results do not show
that all 27 earlier map failures were resolved or that a military unit
finished loading.
