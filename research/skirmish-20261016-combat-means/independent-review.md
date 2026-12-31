# Independent review of combat value averages

The repeat run matched all 210 recorded cases across the original and v14
releases at three precision settings.

| Outcome | Cases |
| --- | ---: |
| Returned a result | 150 |
| Stopped at a required dependency | 54 |
| No values remained after trimming, so the test stopped before division | 6 |

Six focused tests passed, including four earlier combat value checks. The
review tested how ability changes affect the calculation, which values are
discarded and when invalid inputs stop processing. One test deliberately
changed base power during the calculation. That change was synthetic.

The sample covered ten definitions and finite numbers. It cannot establish
averages for the full game, final values for individual units, startup
settings or battle readiness.
