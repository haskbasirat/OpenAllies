# Public networking references — October 16, 2026

The review found useful information about finding games and connecting
players. It did not demonstrate an online match. The main unresolved
questions were whether two players on separate internet connections could
join the same game and whether the service could provide approved maps and
rankings.

## Sources, versions and rights

| Source | Reviewed revision | Scope |
| --- | --- | --- |
| [nitrocaster/GameSpy](https://github.com/nitrocaster/GameSpy/tree/d1deb2d1a951cf77933dda040b8d311cc09815a7) | `d1deb2d1a951cf77933dda040b8d311cc09815a7`, January 29, 2016 | The Common 2.06.00 and Peer 2.07.00 changelogs end on December 12, 2007, after the 2004 game. |
| [OpenSpy Core](https://github.com/openspy/openspy-core/tree/221c6a7931914362a04ffe6f374957eff2fe1bac) | `221c6a7931914362a04ffe6f374957eff2fe1bac`, January 4, 2026 | The public repository cannot establish which version or settings the live service used. |

The review covered 44 selected files. The GameSpy mirror's `license.txt`
sets out BSD-3-Clause terms, including notice retention and non-endorsement.
The original copyright notices were retained. The review covered selected
files only. It did not establish rights for every dependency or change the
separate restrictions on Gamebryo material.

The reviewed OpenSpy Core revision had no project-wide LICENSE or COPYING
file. GitHub listed no license. No project-wide grant to reuse or redistribute
the software was verified. Nothing downloaded was built, installed, run or
included in OpenAllies.

The exact GameSpy version used by Axis & Allies remained unknown. The two
references also listed different versions for connecting players behind
routers. Neither source alone establishes compatibility with the game.

## What the service checks found

[Issue 33](https://github.com/openspy/openspy-core/issues/33) was open with
no comments at the time of review. The reporter suggested that missing game
registration or a different way of requesting the map list could explain
the problem. The maintainers had not confirmed those explanations.

- **October 11.** An earlier check found groups for `aarts` and `aartsd`
  and received a valid but empty server list. It did not demonstrate that a
  host could advertise a game or that a remote player could join. This review
  did not repeat that check.
- **October 16 at 20:31 EDT.** Both `gamestats.openspy.net/aarts/maps.txt`
  and `/aarts/ranks.txt` returned HTTP 404 with empty responses. These
  checks used no credentials. No login, hosting advertisement or attempt
  to connect two players was made.

The historical GameSpy map address was
`http://gamestats.gamespy.com/aarts/maps.txt`. An unsuccessful request to a
different address does not establish how the game obtained the list.
Finding a game group and retrieving the approved maps are separate results.

## Unranked and rated play

An empty approved-map list allows no map to qualify for rated play. The
earlier v14 review covered an unranked fallback. This reference review did
not establish the same result in OpenAllies.

The installation listed five local rank thresholds of 1, 50, 250, 500 and
1,000. The historical online values were unverified. An empty rank response
failed the expected count. Working rated play would also need valid map
approval, score validation and successful submission and retrieval of results.
Making two text files available would still leave those checks open.

## Internet access and remaining checks

The public material describes a service that helps players find one another
over IPv4. It does not promise to carry every match's traffic or guarantee
connections through every router, carrier network or firewall. A separate
relay would need hosting, bandwidth and its own tests. None was deployed.

Earlier tests covered local connections and simulated packet loss. A report
of two players joining on the same Wi-Fi network also left remote access
unverified. Two Windows PCs on separate internet connections were unavailable.
The following checks therefore remained open.

- Sign in, chat, browse rooms, advertise a host and join from another network.
- Transfer a map or save, confirm that both players receive the same content
  and finish a match with both simulations in agreement.
- Check disconnection, reconnection, a change of host and error handling.

The review did not repeat the networking tests or change any account, server,
host listing, game release or system setting.
