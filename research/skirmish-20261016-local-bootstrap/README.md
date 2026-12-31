# Local session startup

## Checkpoint 1

This check covered a fresh local session through creation of the first human player. The player could hold a selection before receiving a kingdom. Replacing the kingdom refreshed that selection context. The tests also checked that a failed replacement preserved changes already made.

- **Session and selection.** `native-bootstrap.json` records 24 cases across the original and v14, with four inputs and three precision settings. Each case included three kingdom replacements, 72 in total. The test caption was “All Units”. The installed text used “Group”.
- **Clock.** The 336 timing cases covered signed time differences, large samples and 64-bit wraparound. A separate Windows check used the live performance counter.
- **Results.** Four unit tests and four external tests passed. The external checks used Windows timing and identifier services, both sets of localization data, and a test nickname and profile key. Earlier runs included a queue-count measurement error and build failures.

The checks used a custom build and assumed successful allocation and system services for the recorded cases. The tests left the original files and profiles unchanged.

Hosting, launch settings, player and AI assignment, order authority, fixed selection groups, network transport and a playable battle were still outstanding.

## References

Windows API documentation checked on 2026-10-16.

[GetTickCount](https://learn.microsoft.com/en-us/windows/win32/api/sysinfoapi/nf-sysinfoapi-gettickcount),
[CoCreateGuid](https://learn.microsoft.com/en-us/windows/win32/api/combaseapi/nf-combaseapi-cocreateguid),
[QueryPerformanceCounter](https://learn.microsoft.com/en-us/windows/win32/api/profileapi/nf-profileapi-queryperformancecounter),
[QueryPerformanceFrequency](https://learn.microsoft.com/en-us/windows/win32/api/profileapi/nf-profileapi-queryperformancefrequency).
