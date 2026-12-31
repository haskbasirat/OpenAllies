# Deploying recruits from a building

17 October 2026

The checks covered where recruits appear, which direction they face and whether their destination lies inside a circular or rectangular building footprint. They also covered failed creation attempts and cleanup.

Across 1,662 runs of the original game and v14, the comparison included 168 deployment cases, 12 checks of building data, three initialization checks and 648 footprint cases. Both focused tests passed.

## What the installed game data revealed

Of 1,028 definitions checked at three arithmetic settings, 988 had no deployment information. Of the remaining 40, 39 loaded correctly. The US infantry headquarters had an extra decimal point in one coordinate. A [follow-up check](POINT2-README.md) resolved that error.

The separate check of recruitment lists had only compiled. A full mission still needed to show recruits appearing and acting on their first orders.
