# Preparing local players for a battle

Preparation matched a kingdom by its exact name and selected the first matching slot. The player's selection context changed with the kingdom. Normal AI setup used the profile name for both the display and profile names. The editor could instead display the nation name.

The AI queue grew beyond its initial four entries. The check reached nine entries, so the starting capacity does not establish a four-player limit. Map text changes worked for unique, existing ASCII keys. Missing, ambiguous or unsupported keys could leave a partial change and produced an error.

## Checks

All recorded cases covered the original and v14 across three precision settings. Repeat tests checked the results and the changes retained after failures.

| Evidence | Cases | Coverage |
| --- | ---: | --- |
| `native-prepare-players.json` | 42 | Kingdom lookup and player assignment |
| Map text test | 72 | Changes to existing map text |
| `native-setup-ai.json` | 54 | Queue growth and names containing a null character |
| `native-create-sai.json` | 42 | AI requests and their order |
| `native-node-frame-fields.json` | 12 | Session reset and attaching or detaching the recording stream |

One map-text retry failed to compile because of unrelated changes. The successful runs assumed memory and text services were available and did not cover overlapping requests.

Launch settings, the application transition, recording setup, AI activation and a playable battle still needed integration. These checks did not exercise network transport or internet play.
