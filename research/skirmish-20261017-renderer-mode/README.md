# Choosing graphics settings on computers with more memory

17 October 2026

Two Windows startup checks recorded the original game choosing its low-memory graphics policy. A separate comparison showed how it could make that choice even on computers with more than 2 GiB of RAM.

OpenAllies uses the computer's reported physical memory and keeps the original threshold of 700 MiB for deciding which graphics resources to request in advance. That threshold does not limit how much memory the game or graphics card can use.

All 108 comparison cases matched across the original game and v14 after a problem with the test setup was corrected. Three client tests passed, including a Windows memory check, and all six combined graphics and view tests passed. The change concerns the initial choice of graphics resources. It does not measure frame rate or change gameplay.
