# RWD archive review — 2026-10-16

The archive listings agreed for **14,748 of 14,748 entries** across the ten
installed Axis & Allies archives. All 11 focused tests passed. A separate
check of the 732-byte `AVars_version.tgi` file in `Data.rwd` also matched
the earlier reference. Every original archive was unchanged after testing.

| Archive | Entries |
| --- | ---: |
| Data.rwd | 13,428 |
| Music.rwd | 34 |
| Speech.rwd | 100 |
| Video.rwd | 42 |
| Video_En.rwd | 10 |
| skins/GBR.rwd | 226 |
| skins/GER.rwd | 220 |
| skins/JPN.rwd | 233 |
| skins/RUS.rwd | 229 |
| skins/USA.rwd | 226 |
| **Total** | **14,748** |

The listing check covered file names, sizes, order and identifiers.
Some labels in the public tool could be mistaken for file types, but
the installed archives did not support that interpretation. The comparison
found no reason to change the OpenAllies reader.

## Public reference and credits

The [pinned upstream README](https://github.com/csernib/rwd_edit/blob/bea1f4e6040befe5fee6ec28d3d0670219049c6f/README.md#L1) for csernib's RWD editor lists both Kohan II: Kings of War
and Axis & Allies. The [qualification at line 20](https://github.com/csernib/rwd_edit/blob/bea1f4e6040befe5fee6ec28d3d0670219049c6f/README.md#L20) says the author tried Kohan II and had
never tried Axis & Allies. The README also limits packing to replacing
existing entries. It does not offer adding or removing files.

The reviewed revision was `bea1f4e6040befe5fee6ec28d3d0670219049c6f`,
dated 2024-02-09. Only `LICENSE`, `README.md` and `rwd_edit.cpp` were
downloaded. The license states **CC0 1.0 Universal**, and the source
repeats the CC0 notice and credits watto.org. The notices were retained.
The secondary specification was not used to establish compatibility.

## Limits

No Kohan archive was available. The public tool was never built, run or
incorporated into OpenAllies. These results cover the installed listings
and one small file. They do not verify the contents of every entry, the
original game's loading behavior or repacking after a file changes size.
No game assets, saves or releases were changed.
