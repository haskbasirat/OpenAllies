# OpenAllies · Battlefield detail, multiplayer and AI

Development 47 · Windows tests, 30 December 2026

Two players who join a lobby together now get their own seats. In the failing games both guests thought they were player 3, so player 2 could never vote ready. The host now saves the lobby and the next command to process together for each new guest.

## What players will notice

- **Modern graphics.** Water catches the light, terrain shows more relief, and fire and smoke respond to the scene. Engineers, anti-aircraft units and mobile guns have distinct flags.
- **Effects and wrecks.** Flame and rocket trails travel with each shot and stop emitting on impact. The original vehicle no longer flashes through its wreck when fog updates. Long battles skip unused animation poses.
- **Multiplayer recordings.** When you drag to set the final direction of a move, the replay now keeps that direction.
- **Launcher updates.** Each update uses its own backup folder. The launcher retries cleanup of confirmed successful installs, so a locked file left behind on Windows no longer blocks the next update. It keeps incomplete backups.

- **Joining a game.** Cancel or time out and you can retry or refresh without reopening the LAN browser. Locked games ask for a password first. If an earlier Epic search times out while you type, it leaves the password prompt alone.
- **During a match.** The pause and speed controls follow the session. A delayed duplicate packet no longer resets the countdown for a missing player. Lost orders can be resent sooner, and a failed reply to a server search no longer interrupts the host.
- **Giving orders.** A quick right-click now issues a move even when the mouse button goes down and up in the same frame. Drag to choose a facing or hold the queue modifier to plan several moves.
- **AI construction.** An AI truck that stops just short of a clear site can retry once from where it stands if the building would occupy the same footprint. At higher speeds, the AI waits for a pending order to reach the truck before deciding it failed.
- **AI research and abilities.** A lab missing a prerequisite no longer prevents a second, eligible lab from offering the technology. Commanders check a power's target and availability before issuing the order and marking the area for a follow-up attack.

## Multiplayer tests

In three consecutive Berlin tests, a host and two guests joined with a fourth seat filled by an AI commander. We dropped packets in both directions for one guest. The guests' simulation checks matched the host for at least 2,088 consecutive ticks in every run. A separate test deliberately changed one client's random state and both sides identified the desynchronized client.

| Check | Result |
| --- | --- |
| Simultaneous joins before the fix | 3 of 3 attempts stalled |
| Same three attempts after the fix | 3 of 3 started and stayed in sync through the test, with 457 dropped packets in total |
| Repeat after gameplay changes | 2,088 shared ticks per guest, 172 packets dropped, 0 scripted player orders refused |
| Combined release source | 2,088 shared ticks per guest, 174 packets dropped, 129 scripted orders accepted, no synchronization failures |
| Separate two-process test | 340 shared ticks with no mismatches |
| Loss and reordering test | 488 packets dropped, 176 delayed, 155 orders replayed and 30 synchronization checks passed |
| Lobby and session tests | 19 passed, including separate ready votes and country selection |
| Map transfers | 10 passed, including loading a received scenario and retrying after a rejected download |
| Epic Online Services | Live device sign-in and lobby search passed |

The packet loss tests used separate processes on a single Windows PC over local UDP. The Windows x64 and Linux x64 downloads took turns hosting a locked Internet room on one PC. Both rejected a wrong password and accepted the corrected one. Both games stayed in sync for all 342 shared ticks with Windows hosting and 343 with Linux hosting. Linux ran under WSL. We still need full matches on separate computers and gameplay checks on macOS.

## How closely does it match the original?

A film supplies the players' orders. A checkpoint compares the resulting simulation with the recorded game. An AI test is harder in a different way. OpenAllies must choose and issue the orders itself.

| Recorded battle | Matching checkpoints |
| --- | ---: |
| Berlin 2v2 · v14 | 1,187 / 1,187 |
| Comrades 2v2 · v14 | 951 / 951 |
| Farmhouses free-for-all · v14 | 1,818 / 1,818 |
| Kursk 2v2 · v14 | 1,318 / 1,318 |
| Kursk heavy combat · 16.1 | 197 / 197 |

Across the four v14 battles, all **5,274 checkpoints** and **13,047 sampled states** matched, including movement, combat, production, supply and fog of war. The separate heavy-combat run reached the final update at tick 13,280.

In a broader set of 37 films checked against 16.1, 13 matched throughout and three Berlin recordings diverged. The remaining 21 were for other game versions and the strict test skipped them. Across the 16 tested films, **2,863 of 3,366 checkpoints** matched (85.1%). The three remaining Berlin results were 397/588, 282/588 and 282/288. These figures cover the listed tests. They don't measure overall game completion.

## Independent AI

We compared four short Kursk recordings. Each exact order requires the same delivery tick, commander, sending units, command and parameters. The last column provides the AI with extra clock information for diagnosis.

| AI seed | Film playback | AI using seed alone | AI with timing help |
| --- | ---: | ---: | ---: |
| 4770 | 123/123 | 18/18 | 18/18 with estimated start |
| 8251 | 122/122 | 1/24 | 21/24 with estimated start |
| 4534 | 132/132 | 0/19 | 7/19 with measured timing |
| 4845 | 131/131 | 0/15 | 15/15 with measured timing |

The films matched **508/508 checkpoints**. The independent AI matched **19/76 orders** at the exact recorded time using just the seeds. The extra timing information is available only during testing. It includes planning and queue timings for the newer recordings, where instrumentation can itself slow the game.

In the 8251 game, the motor pool now finishes after the truck's first approach fails. This changes later decisions. The exact score stayed at 1/24 and the number of orders matching in sequence when timing is ignored went from 14 to 11. In the 4534 game, the first difference with measured timing is research at record 493. The original selects Military Surplus and OpenAllies chooses Conscription.

## Repeatability

We ran 24 AI skirmishes for ten simulated minutes each on Berlin, Kursk, Moscow and Stalingrad, then repeated them with a different number of workers. All 2,880 sampled states and activity counts matched between runs. Twenty-three of the 24 games saw gunfire. None had finished by ten minutes. This checks whether OpenAllies repeats its own results consistently.

In these runs the AI stopped making three previously rejected special-ability requests. Two other orders were refused, one for a missing requirement and one for an unreachable deployment site.

We extended eight of those games to a limit of one simulated hour each. Every game repeated its first ten minutes and saw combat. Three ended in victory and the five still running at the limit all saw gunfire during the final five minutes. The simulation recorded 94,279 shots and 54 refused orders across those eight runs. The most common reason for refusal was insufficient funds for air attacks or reconnaissance.

## Test scope

On the combined release source, 509 game tests, 52 launcher tests, 42 updater tests, 405 simulation tests, 155 networking tests and 10 AI comparison tests passed. The launcher-to-game graphical test and a network-dependent updater test were skipped. Six fresh recordings matched all 591 checkpoints in the viewer.

OpenAllies save and resume passed. Three optional tests failed while reloading original-format .RSG saves rewritten after play. Original battle save import and export remain unavailable.
