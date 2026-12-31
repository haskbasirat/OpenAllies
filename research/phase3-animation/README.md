# Phase 3 animation inspector

The inspector added 41 models with 65 recoil clips. The set includes tanks and self-propelled guns from all five nations, five halftrack artillery models, four national battleships, the high-resolution USS Texas and four artillery bunkers. The five earlier infantry models and their 20 clip bindings were unchanged.

The inspector now offers **46 models and 85 model–clip pairings** using 69 distinct KF files. The new models contain 1,390 transform nodes, 298 visible meshes and 32,399 vertices.

## Coverage and gaps

- All 1,900 NIF models and 581 KF animation files passed the inventory check. Of the models, 743 had embedded controllers and 119 covered building deployment or packing. See `source-inventory.json`.
- `animation-catalog.json` lists 3,580 candidate animation references that resolved and 16 that did not. The declarations referenced 500 of the 581 KF files. The German artillery bunker's disabled animation was missing. Its enabled recoil clip remained available.
- Thirteen selected model families were excluded. Ten command-vehicle portraits and the Japanese battleship used unsupported animation curves. The Japanese and Russian artillery bunkers had unresolved animation targets. See `family-coverage.json`.
- All 43 referenced PNGs were present. Three untextured meshes lacked texture coordinates. They display in constant color. A textured mesh missing those coordinates is rejected.

## Results

Six Rust tests passed, covering 105 unchanged infantry poses and 366 poses from the new families. Each new clip was sampled at five times, in addition to the model's starting pose. All 65 clips displaced visible geometry. Against the independent Python/PyFFI reference, the maximum position error was `9.536743e-7` and the maximum normal error was `1.1920929e-7`.

Three Python tests checked unsupported curve types and preservation of constant channels. A further 1,390 checks covered source identity, model structure, resources and the unchanged Phase 2 cache. The recorded export and published file lists are in `assets-cache/animation/families-manifest.json` and `promoted-families.json`.

These results apply to the inspector at the clips' authored times. They leave open battlefield timing, animation blending, movement, firing events, turret targeting and wheel motion. Building packing and deployment were inventoried only. GPU rendering, independent client acceptance and release packaging required separate checks. The original artwork and the earlier model files were unchanged. The gameplay reference remained v14.
