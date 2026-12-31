# Phase 8 map restoration

Restoration agent · Rounds 2–4 recorded on 2026-10-15

All 18 maps that completed record loading passed the next step, which
restores scheduled updates and reconnects saved objects. Both tutorials
still stopped earlier. Reaching this step did not establish that a map
could start a playable battle.

## Results by round

| Round | Findings |
| --- | --- |
| 1 | The 80-map inventory contained no nonempty kingdom recruitment list. The terrain speed review had not started. Changes to the definitions catalog left two test expectations unresolved. The actor test counted 1,959 against an expected 1,646. The source test counted 1,647 against 1,847. |
| 2 | Transport, nested organization records and occupant slots were connected to loading. All 2,194 distinct saved unit decision records belonged to individual units. None covered regiments or aircraft. Missing layout data blocked 1,067 organization records. A total of 273 records needed localized display names. |
| 3 | The display-name backlog reached 470 records. Numbered names now use the kingdom's saved counters. In 18 cases where a city had lost its zone, the affected record was skipped and the map continued loading. |
| 4 | The remaining recorded stops were 1,067 organization records that needed layout data and 2 font formatting sequences in developer-map text. The 18 maps that reached post-load all passed that stage. |

## Object creation and placement

Creation checks covered 123 cases. Member placement covered 240 cases
across three precision settings. Of those, 238 matched exactly and 2
rejected nonfinite inputs. The conversion agent took over creation work.
Connecting creation and placement to the live world remained open.

## Remaining gaps at this checkpoint

- Restored organizations still needed formation, leader, morale, property,
  recruitment and combat behavior. Saved paths and commands also needed
  to reach the units that use them.
- Missing definitions and changed object classes needed distinct recovery
  rules. Kingdom statistics and single recruits needed separate checks.
- Headquarters needed their slot counts. Later steps included world
  initialization, lighting, miscellaneous map data and replacement of
  converted objects. Those steps were outside the 18-map result.

The [saved-component notes](../phase8-saved-components/requests-to-lead.md)
distinguish the available component checks from full map restoration.
