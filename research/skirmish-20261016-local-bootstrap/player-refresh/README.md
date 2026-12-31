# Initial local player assignment

During ordinary local setup, the host cleared the selected map's handicap, assigned the human player and then applied the nation and faction settings. Earlier changes remained visible if a later service failed. The staging lists stayed empty through reset and first-player setup.

The original and v14 comparisons passed 30 initial cases and then 120 expanded cases across three precision settings. The expanded set in `native-refresh.json` included empty, eligible, independent, disabled and multiple player records, with all combinations of present and absent nation and faction information. The test settings were synthetic.

An early check assumed the wrong initial state for an unassigned player. Later attempts corrected that expectation and an incomplete lobby check. Build failures also blocked early checks, including runs with installed game data. Capturing the map settings alone did not establish a match. A successful comparison against the final build was still required.

This work excluded remote players, populated staging lists, memory allocation failures and changes made during another update. The checks stopped before launch and did not demonstrate a live Windows map load or a playable battle.
