# Development 10 · Pending visual effects

Effects requested before a scene was available had to reach the correct scene once it opened. The checks covered repeated requests, muted effects and interruptions while processing a queue. If delivery failed, the pending requests had to remain available.

The comparison covered **120 cases** across the original game and v14 at three precision settings. The repeat check and all three focused tests passed. Earlier results that treated separate requests as one were excluded.

One difference remained. With effects enabled, pending requests and no scene, the reference game could repeat indefinitely. OpenAllies stopped the operation and reported failure. These checks did not establish how the effects looked in battle.
