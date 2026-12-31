# Development 10 · Chaparral wall appearance

A review found one wall with two possible appearances. The game data listed a chaparral wall (`chaparral_wall`), but looking up its name later returned the temperate wall (`temperate_walls`). Using the later result everywhere could hide the original model.

The proposed comparison would check the original appearance and the later replacement separately. It would also verify that the wall retained its correct shape and effects.

This was a research proposal. No game behavior changed, and the team had not confirmed the final appearance on a loaded map.
