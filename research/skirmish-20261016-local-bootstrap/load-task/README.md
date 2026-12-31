# Queuing a local game load

The session and the loading queue referred to the same job. A job could finish successfully only after the worker returned a mission matching the selected map, source and mode. A mismatched result was rejected. Worker errors retained a diagnostic and left the job unresolved. Polling or queuing alone could not start a battle.

The original and v14 comparisons in `native-task.json` covered 36 task creation and publication cases across three precision settings. They stopped at queueing. They did not demonstrate that the worker ran or loaded a map.

The recorded build passed 38 networking tests. Two earlier checks apply only to the versions tested. Later startup and diagnostic changes still needed a combined test.

Handling failed loads, completing world and roster setup, and starting recording remained open. The checks did not launch the original game or modify its assets.
