# Development 10 · Precision during scene startup

Two Windows v14 runs using the same dgVoodoo configuration showed **53-bit precision with rounding to nearest** when the map grid began and finished loading. Both measurements came from the main thread. They corrected an earlier prediction of 24-bit precision.

The observations ended when the grid was ready. They did not establish the precision used later in the battle, on a separate simulation thread or with a different graphics driver. The review used existing results and left the game's precision settings unchanged.
