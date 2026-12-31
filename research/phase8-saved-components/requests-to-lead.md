# Phase 8 saved unit and building data

Saved-components agent · Rounds 1–5

This review covered how saved transports, regiments, buildings and their
occupants return to a map. A component could pass its own checks while the
map still waited for a missing unit, layout or scheduled update.

## Shipped map inventory

| Area | What the checks established |
| --- | --- |
| Transports | All 47 transport records across 80 maps loaded. Every one had empty cargo and no layout, so those maps did not test occupied transports. A separate check covered 9 cargo cases for summoned units. |
| Regiments and flocks | All 1,082 organization records in save versions 8, 9 and 10 contained nested member records. In 917 cases the first slot held a member. Restoring the group requires restoring its individual members, including their saved decisions. |
| Building occupants | The slot lists matched all 168 records across 40 maps. Each available slot takes its corresponding saved occupant. Every shipped occupant type supplied health data. Missing health data remains an error. |
| Headquarters | The second tutorial contained 2 headquarters records. Round 5 added support for reading headquarters data. Connecting it to the complete map loader still required slot counts, badge assignments and pending items. |

## Findings that affect restored games

**Names and ownership.** Localized names use the saved text or a language
lookup. A missing language key yields empty text. The [restoration review](../phase8-restoration/requests-to-lead.md)
corrected an earlier assumption about numbered names. The owner's saved
kingdom counters determine the next number.

**Scheduled updates.** Eight checks showed that searching the current
schedule can find another owner's event and miss the same owner's events
in other time slots. Removing matching events has a different rule. It
removes every matching event for the requested owner. Both operations were
added in round 5, and the existing world tests passed.

**Zones.** The review distinguished the updates for settlements, characters
and walls from the creation of zones for occupied buildings, cities and
walls. The actor-creation agent had already covered the latter behavior.
Checks of the discovery radius covered 24, 53 and 64 bits of precision.

## What remained open

After every object is registered, the game restores its links and scheduled
updates before starting the world and replacing converted objects. The
tutorials did not exercise every recovery case. Outstanding integration
included missing required objects, settlements, group targets, and
recruitment records that refer to a lost unit.

Group membership, experience, inherited properties, ability ranks and
recruit pairing needed their respective gameplay systems. A separate
difference remained in the partial state left after an unknown layout
identifier caused an error.
