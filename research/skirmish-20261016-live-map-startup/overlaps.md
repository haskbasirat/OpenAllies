# Tracking overlapping objects during map loading

The tests checked when a unit forgets an expired overlap, adds a new one
or skips the search. Expired entries were removed before the next search
and stayed removed if the search later failed. Duplicate entries remained
separate.

## Results

- The original and v14 releases were compared in 342 paired cases
  (684 runs). A further 48 pairs (96 runs) covered unusual time values,
  including very small numbers, zero, infinities and invalid numbers.
  The repeat check covered all 390 pairs.
- A separate test tracked more than 1,024 entries without confusing a
  removed entry with a later one. This does not establish an unlimited
  capacity.
- Tests using tutorial02 records and terrain confirmed that earlier changes
  to both objects survived a deliberately introduced error.
- A further 1,296 pairs (2,592 runs) checked visibility memory. Areas,
  cameras and scenery have different rules from units and kingdoms.
  Scenery was excluded before the usual visibility checks.

## Limits

The first comparisons supplied the nearby objects. A separate kingdom
example used controlled activity settings and a search containing only
itself. The tests did not cover ordinary military units colliding with
one another, walls or parent objects, live navigation or an entire map start.
