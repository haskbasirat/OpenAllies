# Application mode during startup

The application starts in mode 1 with no pending change. It tracks this mode separately from session, map and saved-world settings. When a requested change fails during a service reset, the new mode can already be visible. The change flag is set only after both optional resets have been handled.

The comparison covered 270 cases across the original and v14 at three precision settings. Both tests passed, covering startup values, mode changes and the state left after a failure.

The checks excluded memory allocation failures and changes requested while another change was in progress. They did not establish that the client completed the launch notification or started a mission.
