# Registering units in a city's area

17 October 2026

In Firefight attempt 20, the city finished initialization and joined its kingdom. Registration stopped when the game needed to handle entry into the city's area. The 566 preceding objects had completed setup, but the map did not finish loading.

The original game and v14 comparisons covered 57 paired cases across 114 runs. They included missing areas, dead units, units without an owner, duplicate candidates and failure while scheduling an accepted candidate.

The shared city checks covered 132 cases. New tests for 24 early decisions and an area belonging to a different city still awaited execution. A type error was corrected and a build check passed before the last changes. No successful mission start was recorded here.
