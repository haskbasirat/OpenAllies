# Loading saved teams and kingdoms

The checks covered team membership, kingdom colors, recruitment choices,
resource flows and diplomatic relationships. The tutorial02 example used a
fresh load at each of three precision settings. Another map loading check
later reached registration.

## What changed during loading

Current resource flows were cleared without erasing stockpiles. Team
membership preserved repeated entries. Recruitment considered units before
trucks. The relationship checks covered two kinds of diplomatic ties and
allowed empty places in the list of major kingdoms.

A kingdom could not claim an occupied slot, even if it already held that
slot. An error later in registration could leave earlier updates in place.
The tests rejected invalid positions and requests that would leave
uninitialized gaps.

## Test coverage

| Check | Cases |
| --- | ---: |
| Team setup, placement inputs and color counts | 72 |
| Initial kingdom lists | 6 |
| Assigning color numbers | 48 |
| Kingdom registration | 48 pairs, 96 runs |
| Team and kingdom relationships | 48 pairs, 96 runs |

The reference checks used the original and v14 releases. Some tests
supplied unit initialization, eligibility or relationship data. They did
not establish live diplomacy, registration with active AI, older save
scheduling, team placement error reporting or a complete battle start.
