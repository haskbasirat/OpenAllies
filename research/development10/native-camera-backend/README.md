# Development 10 · Camera and click alignment

The camera tests checked whether a point on screen could be traced back to the right place in the game world. They covered a view that filled the window.

Of 150 reference cases, 144 reached the calculation. **120** produced a usable view and **24** had no valid viewing direction. The client correctly rejected those 24 for picking. Six cases depended on other camera state and were excluded. Both focused tests passed after correcting the expectation that every view would support picking.

A partial viewport, a live camera in a running battle and actual unit orders still needed verification. No new graphics test ran at this checkpoint.
