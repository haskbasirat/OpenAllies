# ByroRedux and model transparency

**Review date · 2026-10-16**

The material review used the ByroRedux Rust NIF parser to check how much transparency information the model converter preserved. Repeating the game-data checks requires the original models from a local installation.

## Results

The corpus team tested 16 models. Fifteen loaded completely. In those 15, all **95 transparency properties** agreed with the independent PyFFI reading. Eleven models had transparency properties and four had none. The remaining model, `AirplaneDeath.NIF`, stopped at 16 of 231 declared blocks because the parser lacked support for the older `NiVisData` format.

All 15 complete models converted successfully. The converter now retains the authored flags and threshold from ByroRedux’s [`NiAlphaProperty` record](https://github.com/matiaszanolli/ByroRedux/blob/fa7591ca28b935ae411ecb1d1378843abdb77a5e/crates/nif/src/blocks/properties.rs#L94). Every previously exported field stayed the same. Older models without this metadata still load. Conflicting or incomplete metadata is rejected before any mesh changes.

| Check | Result |
| --- | --- |
| Asset suite | 19 passed, 1 previously ignored. The suite included 3 new tests. |
| Client | Release build passed. Both new conflict tests passed. |
| Independent review | Repeated the 3 asset tests and 2 client tests and found no blockers. |

The parser library check passed. An offline metadata check lacked an unused optional dependency. The repeat runs covered the same two client tests and did not increase the test count.

## Limits

The sample does not establish coverage for all 1,900 installed models or verify the final appearance of transparency. The review also left open how the parser handles coordinate conventions, scene roots, old texture settings and billboards. The renderer and its blending and depth defaults were unchanged. No original models, converted assets or caches were rewritten.

## Source and licensing

The reference was `matiaszanolli/ByroRedux`, commit `fa7591ca28b935ae411ecb1d1378843abdb77a5e` on `main`, dated 2026-10-17 00:43:11 UTC (2026-10-16 locally). The selected source covered 306 files, including 298 Rust files. The local `source-manifest.json` records their origins. The project credits the record definition in the converter and material types. The review did not vendor the parser.

At that revision the [workspace manifest](https://github.com/matiaszanolli/ByroRedux/blob/fa7591ca28b935ae411ecb1d1378843abdb77a5e/Cargo.toml#L43) and [README license section](https://github.com/matiaszanolli/ByroRedux/blob/fa7591ca28b935ae411ecb1d1378843abdb77a5e/README.md#L562) both stated MIT. The review found no root LICENSE file. GitHub returned no detected license, and the individual `core` and `nif` manifests did not inherit the workspace license in Cargo metadata. The original README, Cargo manifest and `THIRD_PARTY_NOTICES.md` were retained unchanged. Those notices separately cover AMD and AgX components. The review supplied no missing license text or copyright notice.

The local evidence includes `corpus/alpha-cross-check.json`, `aa-assets-tests.log`, `alpha-conflict-tests.log` and `independent-review/independent-review.json`.
