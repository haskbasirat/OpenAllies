# Model, archive and camera checks

16 October 2026 · Historical test report

## What passed

- **Models.** [ByroRedux](https://github.com/matiaszanolli/ByroRedux) read 15 of 16 selected models without reporting an error. Fourteen also passed the stricter file check. That check excluded the older water file. `AirplaneDeath.NIF` stopped after 16 of 231 blocks. The sample covered only 16 of the 1,900 files in the inventory.
- **Archives.** The comparison covered 14,748 entries in ten archives and found no differences in the recorded metadata. All eleven archive tests passed.
- **Assets.** Nineteen tests passed, one was skipped and both transparency checks passed. Full animation playback and visual agreement were still open.
- **Camera.** The projection check passed 1,536 cases across three precision settings. This result alone cannot establish that two rendered scenes look the same.
- **Combat.** The 210 checks included a limited sample of ten definitions. Coverage of all 1,028 definitions and a complete playable battle remained open.

## References and credits

[ByroRedux](https://github.com/matiaszanolli/ByroRedux/tree/fa7591ca28b935ae411ecb1d1378843abdb77a5e) declares MIT in its README and Cargo metadata. The reviewed revision had no standalone root license file. Third-party notices still apply.

Related references include the [Kohan II announcement](https://store.steampowered.com/news/app/97130/view/672876020537229477), [rwd_edit](https://github.com/csernib/rwd_edit) (CC0), [Battleborn](https://github.com/Ensrick/kohan2-battleborn) and the [Kohan widescreen patch](https://github.com/Ensrick/kohan2-widescreen) (MIT). Results for Kohan II do not establish Axis & Allies compatibility or confer rights to the original game.

This review did not cover live multiplayer, campaign completion, full save compatibility or performance.
