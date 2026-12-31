# Phase 8 strategic campaign checks

## Round 2 on 2026-10-14

After the rules parser accepted `Units/USA/usa_carrier.tgi`, the strategic campaign catalog had no unresolved or unverified references. The refreshed data export produced the same comparison results apart from its recorded checksum. The earlier parsing issue in `Game/trigger_elements.tgi` had no separate resolution recorded here.

Quick-battle checks covered 24-, 53- and 64-bit precision. The 24-bit results differed from the other two in army strength, technology bonuses, odds and the reported roll. The project lead selected 53-bit precision as the game default. The checks did not independently confirm the setting during play.

The export test now fails on stale data. It rewrites the export only when `AA_METAGAME_EXPORT=1` is set.

## Round 3 on 2026-10-15

The project lead added the shared trigonometry dependency for army positions on the strategic map. The campaign team added the RMC loader for battle settings and player slots. Earlier startup tests excluded army positions, and the RMC loader still lacked an independent replay check.

## Remaining gaps

- Names, tooltips, messages and the explicit AI creation order can retain localization keys instead of displaying translated text.
- Battles still needed confirmed team relationships, army ownership and resource ordering.
- The 16-kingdom review indicated that `SVars_AA.tgi` overrides `SVars.tgi` for `KingdomsMax`. Independent confirmation of that order was still pending.
