# Development 10 · Unit display and turret defaults

The tests checked the starting appearance of a unit, including each turret’s elevation. If elevation data was missing, the new turret remained present at zero elevation. Units with multiple turrets could grow beyond the starting list size.

Two focused tests passed across **99 paired cases**, or 198 runs of the original game and v14. They covered all 23 interruption points in a representative case and checked that earlier values survived. The tests also covered very small angles and signed zero. Invalid angles were rejected.

These checks covered initial values only. They did not test a visible turret tracking a target or firing in battle.
