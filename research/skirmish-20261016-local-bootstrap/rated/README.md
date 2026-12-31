# Rated-game setting

The host checked the current GameSpy service state and the selected game's mode before applying the RATED rule. In offline mode the proposed value was false. Missing rules and rules of the wrong type were left unchanged. A missing service could not be treated as evidence that the game was offline.

The 1,728 cases in `native-rated.json` covered the original and v14 at three precision settings. They included completed offline cases and online cases that stopped before a rule change. Builder separately checked how duplicate matches, stored values and counter overflow affect rule changes. The comparison and local hosting test passed. A failure test confirmed that player creation could be complete before the name was assigned.

The online checks still needed game-type, property and checksum information in modes 0 and 2. These results do not establish that online rated play or full application startup worked.
