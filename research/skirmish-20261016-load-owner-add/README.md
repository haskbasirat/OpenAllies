# Adding saved units to their kingdom

The checks followed how a kingdom records an object, updates supply and
counts completed units. They covered 216 cases and six setup checks in the
original and v14 releases at three precision settings. Three earlier tests
also passed. The eleven categories describe kinds of objects and do not
limit the number of units.

## Problems found

The first run asked the wrong type of object for its owner. That error was
corrected. The initial tutorial02 comparison also omitted two existing
supply entries. The corrected comparison retained both. A mismatched owner
was rejected before any changes, while a later failure could leave earlier
changes in place.

The tutorial example used a starting location. It stopped when an economy
update was required. The synthetic cases did not establish full economic
updates, research, changes of ownership, destruction, flares or a playable
battle.
