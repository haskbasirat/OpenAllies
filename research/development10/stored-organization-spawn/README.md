# Development 10 · Regiment membership

The team checked how a regiment accounts for occupied and empty positions. Its reported strength should count members actually present, even when the formation has room for more. The checks also considered what happens when recruitment or placement stops partway through.

Two focused tests passed across **888 paired cases**, representing 1,776 runs of the original game and v14. The tests used three precision settings and included occupied positions and interruptions during setup.

The results covered starting values and placement decisions. They did not establish that a complete regiment spawned successfully, that a hero joined it or that it could take orders in battle.
