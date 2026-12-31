# Development 10 testing, 17–18 October 2026

Development 10 let players preview a battlefield and inspect animations. The team fixed a loading freeze and got two maps through startup checks, but neither map opened as a playable battle in the packaged client.

## 17 October · Startup and release

The second tutorial loaded 436 records. Firefight loaded all nine team and country records, and a later placement check distinguished 21 intentionally skipped entries from failures. These checks stopped before players could give orders.

Earlier test runs had unresolved failures, including a vehicle tire issue that still needed a repeat check. The release results below cover the published diagnostic checks only.

The first release candidate failed two checks against outdated expectations. The corrected candidate passed all 8 command-line checks, 55 mechanics checks and 24 world checks. The inventory covered 80 maps, 225,851 placements and 1,847 models. All 2,386 Firefight records passed the file check.

The menu, custom game setup and player name field worked. The map and headquarters previews ran on Vulkan and the infantry preview ran on DirectX 12. Those tests did not exercise the packaged Start button. A follow-up Fall of Berlin test reproduced an unresponsive loading screen.

## 17 October · Loading fixes

| Test | Fall of Berlin | Firefight |
| --- | --- | --- |
| Hotfix 01 | The window responded throughout 155 seconds of observation. Loading was still in progress. | Returning from the menu kept the same attempt. Loading stopped at an error by 125 seconds. |
| Hotfix 02 startup check | Passed in 306.875 seconds | Passed in 130.828 seconds |
| Hotfix 02 packaged game | The scene could not load the required model appearances. | One terrain entry referred to different tile variations. The log also reported a missing environment texture. |

Hotfix 02 cleared the earlier errors involving the game clock, first units, AI settings and loading message. The two startup times came from the second candidate. The final candidate reused those results after confirming that the startup test was unchanged. The team separately tried Start on both maps in the final client. Both windows closed normally, but neither run reached player control.

The final Hotfix 02 archive passed checks on 3,610 entries. All 10,775 files in earlier releases stayed unchanged.

## 18 October · Animation preview

The inspector listed 786 models with animation data and 3,316 clips. These included all 20 headquarters, five corps and 77 building destruction sequences in the test set. The preview still lacked support for 240 animated sources and 47 clips with nonlinear rotations. The interface, graphics and package checks passed. The loading issues above remained open.

These historical builds required a prepared installation with the player's original game files. No original engine or vendor SDK source was incorporated. There was no verified playable battle, separate-computer Internet test or overall completion percentage for this release.
