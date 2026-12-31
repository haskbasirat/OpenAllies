# US infantry headquarters placement

17 October 2026

One coordinate in the US infantry headquarters data contains an extra decimal point. The original game reads the pair as (2.5, 1.5). OpenAllies now reads that placement the same way.

The comparison covered 63 cases in each of the original game and v14, for 126 runs. Some unusual forms accepted by the original, including a number beginning with two decimal points and some suffixes, remain unsupported. Rules for single values and three-dimensional coordinates are unchanged.

A follow-up check read all 1,028 object definitions under three arithmetic settings. Of those, 40 had deployment information and 988 did not. None produced a data error. The check did not demonstrate deployment during a battle.

See the [earlier deployment results](README.md) and the [original plan](point2-adaptation-plan.md).
