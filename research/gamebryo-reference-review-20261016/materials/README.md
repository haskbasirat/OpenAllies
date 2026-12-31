# Material reference review — 2026-10-16

The Gamebryo evaluation documentation explains which material settings can affect a model. The [model census](corpus-summary.md) shows which settings actually occur in the retained meshes. The clearest gap is texture sampling. The ordinary model preview uses fixed settings even for models that request different filters or edge handling.

This review covered documentation, model data and existing test results. No SDK tools, samples, libraries or engine executables ran. No SDK implementation was copied into Rust. The original game, exporters, shaders, caches, builds and releases were unchanged. The rendering tests cited below were not rerun.

## Source identity and citation convention

The source was `Gamebryo-1.1.2-Evaluation.zip`, SHA-256 `171e36a2d6ed8008b9d59711ebcf5ca3d906f7175d5843f821d6f15dc0feaa87`. Its `SDK/Win32/Include/NiVersion.h` lists version 10.1.0.0. The archive manifest records the same internal version string for the game. That match leaves the precise build, platform configuration, renderer and TimeGate changes unconfirmed. The 1.2.2.6 RAR and 2.6 repository supplied no evidence for the material findings.

The archive README records the included license notice and signed-agreement requirements. This review grants no permission to reuse or distribute the SDK. The shared documentation extracts remain outside the project at `<game root>\reconstruction\references\gamebryo-archives-20261016\review-reading-materials`. The archive utility was 7-Zip 22.01 (`C:\Program Files\NVIDIA Corporation\NVIDIA App\7z.exe`), installed separately from the SDK. Checks against game assets require a local copy of the original game.

The local inventory `reference-members.json` lists SHA-256 hashes, byte counts and line counts for the headers and help pages. The help archive is `Documentation/HTML/Gamebryo_1_1.chm`, SHA-256 `2f02a4ffda66beac525fbf4d78bc2ab1697111b2522c444002c24e13c1f4453d`. Citations count physical lines in the headers and HTML starting at 1.

| Alias | Member |
| --- | --- |
| H-TEX | `SDK/Win32/Include/NiTexturingProperty.h` |
| H-ALPHA / I-ALPHA | `SDK/Win32/Include/NiAlphaProperty.h` / `.inl` |
| H-Z / I-Z | `SDK/Win32/Include/NiZBufferProperty.h` / `.inl` |
| H-STENCIL / I-STENCIL | `SDK/Win32/Include/NiStencilProperty.h` / `.inl` |
| H-VC / I-VC | `SDK/Win32/Include/NiVertexColorProperty.h` / `.inl` |
| H-MATERIAL | `SDK/Win32/Include/NiMaterialProperty.h` |
| H-SHADE / I-SHADE | `SDK/Win32/Include/NiShadeProperty.h` / `.inl` |
| H-XFORM | `SDK/Win32/Include/NiTextureTransform.h` |
| H-STATE / I-STATE | `SDK/Win32/Include/NiPropertyState.h` / `.inl` |
| D-TEX, D-ALPHA, D-Z, D-STENCIL, D-VC, D-MATERIAL, D-SHADE, D-XFORM | Corresponding `Ni…Property.htm` / `NiTextureTransform.htm` under CHM `Reference/CoreLibs/NiMain/Main_Class_Reference/` |
| D-PROPS | CHM `Using_Gamebryo/Programmer_s_Guide/General_Topics/Programming_for_Scene_Rendering/Working_with_Properties.htm` |
| D-STATIC | CHM `Using_Gamebryo/Programmer_s_Guide/System_Details/Texturing/Texturing_with_Multitextures_Basics/Static_Multitexturing/Introduction_to_Static_Multitexturing.htm` |
| D-DARK, D-DETAIL, D-GLOSS, D-GLOW, D-BUMP, D-DECAL | Sibling `Dark_Map.htm`, `Detail_Map.htm`, `Gloss_Map.htm`, `Glow_Map.htm`, `Bump_Map.htm`, `Decal_Map.htm` in that static-multitexturing directory |

## Texture behavior

- **Apply modes.** Replace (0) uses sampled color and alpha. Decal (1) mixes texture and vertex color using texture alpha and keeps vertex alpha. Modulate (2) multiplies both color and alpha. Highlight (3) and highlight2 (4) are documented for PS2. Decal mode, decal maps and final transparency blending are separate choices. [H-TEX lines 63–74; D-TEX, “Texture Apply Modes”, HTML lines 641–844.]
- **Map roles.** The documentation distinguishes base, dark, detail, gloss, glow, bump, ordered decals and separate shader inputs. Each map can select its own UV coordinates, sampling and transform. The game’s handling of optional maps and fallback behavior remains unverified. [H-TEX lines 76–130, 141–212, 217–255, 293–315; D-DARK, D-DETAIL, D-GLOSS, D-GLOW, D-BUMP, D-DECAL, whole pages.]
- **Sampling.** Clamping repeats edge texels. Wrapping repeats the image. The SDK describes four combinations across two axes and six filters, including options without mipmaps. The ordinary preview repeats on both axes, uses linear and trilinear filtering with anisotropy 4 and generates new mipmaps. [H-TEX lines 43–61; D-TEX, “Texture Clamping Modes”, HTML lines 475–639 and “Texture Filter Modes”, HTML lines 846–1091. Static `gpu.rs:802`, dynamic `gpu_dynamic.rs:113`, `loading.rs:477` and `:489`.]
- **Transforms.** Translation, scale, rotation, center and composition order can change UV coordinates. Max and Maya use different orders. The SDK distinguishes an uninitialized transform from its explicit identity value. [H-XFORM lines 23–62; D-XFORM, Description/Constructors/Static Constant Instances/TransformMethod, HTML lines 41–70, 142–208.]

The ordinary export keeps a single base texture and UV array. It loses apply mode, additional maps, sampling options and transforms. The preview assumes modulation. The exporter also substitutes the last available UV set for an invalid index. The game's behavior for that case remains unknown. [`reconstruction/tools/convert_models.py:148`, lines 148–152, 204–207; `crates/aa-assets/src/types.rs:189`, `aa-assets/src/types.rs:249`; `crates/aa-client/src/scene.wgsl:54`, `dynamic.wgsl:82`, `loading.rs:55`.]

## Transparency and depth

The SDK documents alpha testing and blending as off by default, with a zero threshold. Depth testing and writing default to enabled with a less-or-equal comparison. [H-ALPHA lines 31–57, 108–121; I-ALPHA lines 16–25; D-ALPHA, Constructors/Alpha Blending Functions/Alpha Testing Functions. H-Z lines 33–52, 77–83; I-Z lines 17–22; D-Z, Constructors and Z-Buffer Comparison Test.]

Earlier checks covered 532 alpha states, 32 ordinary depth states, 1,056 transparency sorting and submission cases, and 22 queue cases. Pixel checks included `ONE/SRC_ALPHA`, strict zero-alpha cutouts and translucent surfaces with writable or read-only depth. All eight alpha comparisons are available. A zero threshold can still have an active alpha test. [`research/phase5-material-render/native-render-state-vectors.json`, `FINDINGS.txt:31`; `research/phase6-material/`; `gpu.rs:157`, `gpu.rs:229`.]

The retained non-team meshes used no blend factors dependent on destination alpha. The opaque viewport cannot support factors 8–10 as tested. Write-only depth, W-buffering, animated bounds and live sorting still need separate checks. [Phase5 `FINDINGS.txt`; `corpus-material-state.json`; phase6 `FINDINGS.txt`; `gpu.rs:164`, `gpu.rs:178`; `transparency.rs:11` and `:133`.]

## Lighting and face visibility

The SDK material defaults are 0.5 for ambient and diffuse colors, zero for specular and emissive colors, 4 for shine and 1 for alpha. Game defaults remain unconfirmed. The ordinary export keeps diffuse color, opacity and emission, and drops ambient color, specular color and shine. [H-MATERIAL lines 33–49, 79–84; D-MATERIAL, Constructors, HTML lines 60–278; converter lines 139–147.]

A material can ignore vertex colors or use them for emission or ambient and diffuse lighting. Flat and smooth shading are independent choices. Every explicit color-routing setting in the retained meshes ignored vertex colors. [H-VC lines 33–52; I-VC lines 17–21; D-VC, Supported Source Vertex Modes/Supported Lighting Modes, HTML lines 91–365; D-SHADE, Description/Constructors/GetSmooth, HTML lines 49–91.]

The ordinary preview uses simplified lighting. Its white material multiplier leaves the existing diffuse tint unchanged. Visual effects have separate support for color and animation. The review did not identify the cause of any particular screenshot difference. [`loading.rs:362`; `aa-assets/src/model.rs:107`; `vfx/extract_nif_effects.py:358`, `:390`, `:415`.]

Face visibility can apply even when stencil testing is off. The SDK describes four draw modes and a platform-dependent default. The ordinary preview distinguishes only two-sided and back-face-culled meshes. Stencil comparison choices differ from the alpha and depth choices. [H-STENCIL lines 30–60; I-STENCIL lines 17–29; D-STENCIL, GetDrawMode and Using the Draw Mode to set Triangle Culling, HTML lines 153–349; `gpu.rs:563`.]

## Inherited properties

A child's texturing property replaces the entire parent property, including empty map slots. The static export agrees with this rule. Live changes to a property, attaching or detaching it, and moving a subtree still need separate checks. TimeGate team-color handling has its own rules. [D-PROPS, HTML lines 35–128; D-STATIC, lines 35–50; H-STATE lines 43–61; I-STATE lines 17–47; `NiAVObject.h` lines 63, 163. Converter lines 178–183; `research/texture-phase2/export_model_materials.py:135`, `:173`, `:189`; `model_fixes.rs:768`, `:798`, `:886`; `research/phase2-textures/REPCOLOR.txt`.]

The [validation queue](validation-queue.md) lists proposed comparisons. The full local census is `original-material-census.json`.
