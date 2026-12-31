# Original authored material census

All **1,847 models** in `research/phase6-material/model-materials.json` matched the recorded source hashes, mesh order, hierarchy, names and geometry counts. The export contained **11,035 mesh rows**. Of the 10,699 retained rows, 7,113 belonged to the non-team-color group. The table counts mesh rows. Shared materials can occur more than once.

The [inventory script](inventory_original_materials.py) uses PyFFI and the nearest level of detail selected for the historical export. The full local results are in `original-material-census.json`. Repeating the census requires a local copy of the original game. Effects, cutscenes and marker meshes are included. A retained mesh may never appear on a given map or use the ordinary model renderer.

| Authored effective state | All retained meshes | Retained non-team meshes | Interpretation |
| --- | ---: | ---: | --- |
| Texture apply=MODULATE (2) | 10,503 | 6,919 | Current ordinary shader assumes modulation |
| Texture apply=REPLACE (0) | 58 | 58 | Ordinary export drops this setting |
| No texturing property | 138 | 136 | Count excludes fallback values |
| Base map only | 10,559 | 6,975 | Dominant authored map combination |
| Base plus glow map | 2 | 2 | Ordinary export drops glow input |
| Base clamp both axes (0) | 941 | 285 | Current fixed repeat addressing differs from retained authored metadata |
| Base wrap both axes (3) | 9,620 | 6,692 | Dominant addressing mode |
| Base NEAREST, no mipmaps (0) | 1 | 1 | Current fixed linear/trilinear sampler cannot represent this authored choice |
| Base BILERP, no mipmaps (1) | 821 | 165 | Current fixed mip-enabled sampler discards this distinction |
| Base TRILERP (2) | 9,739 | 6,811 | Dominant filter choice; appearance at each mip level remains unverified |
| Base map with a texture-transform descriptor | 7 | 5 | Descriptor presence alone does not prove a visible static transform |
| Transform with identity static components | 6 | 4 | No static change established |
| Transform with nonidentity static components | 1 | 1 | Raw V translation 1, with wrap addressing; visual impact is not established |
| Authored vertex-color array present | 5,920 | 2,754 | Array is dropped by ordinary export, but source-routing controls whether it is used |
| Effective source routing=IGNORE (0) | 10,310 | 6,930 | Every **present** effective routing property in this population selects IGNORE |
| Effective source-routing property absent | 389 | 183 | Game default unconfirmed |
| Lighting=E/A/D (1) | 10,237 | 6,857 | Full emissive, ambient and diffuse lighting remains unconfirmed |
| Lighting=emissive-only (0) | 73 | 73 | Ordinary export drops this setting |
| Effective stencil draw=BOTH (3) | 5,660 | 3,393 | Preview supports two-sided drawing |
| Effective stencil property absent | 5,039 | 3,720 | Default face visibility remains unconfirmed |
| Effective stencil enabled | 0 | 0 | No active stencil-buffer use found in this population |
| Effective shade property present | 0 | 0 | No authored flat-shading case found in this population |
| Material ambient is not white | 10,573 | 6,989 | Authored ambient is not exported; nonwhite is not evidence it is visibly used |
| Material specular is nonzero | 3,017 | 2,256 | Authored specular is not exported; visible use remains unconfirmed |
| Material emissive is nonzero | 680 | 680 | Emissive RGB is already retained, but lighting/apply order needs proof |

Every retained row had a material. None had a dark, detail, gloss, bump, decal or shader map, a second UV stream, a nonzero base UV index, an explicit clockwise-only or counterclockwise-only draw mode, or an explicit vertex-color setting other than IGNORE. These results cover only the retained rows. Other levels of detail, particles, external effects and runtime changes can differ.

## Concrete original examples

The examples below belong to the retained non-team group. Mesh numbers follow the converted model order. The local census includes the source hierarchy and original node number.

| Lead | Model / mesh | What the census establishes |
| --- | --- | --- |
| Nearest sampling | `Buildings/Campaign/IwoJimaBeachBunkerMG01/IwoJimaBeachBunkerMG01.nif`, mesh 0 `Scene Root/Plane04` | Filter 0; source SHA-256 `1bd9f840c83a65f3259d12a47b575db16540bc1a777e758b81e0e12991f30008` |
| Bilinear without mipmaps | `Effects/HealthBar/HealthBar.NIF`, mesh 0 `Scene Root/Healthbar/Editable Mesh` | Filter 1; source SHA-256 `240a7ebdd4cda38e69d4ab2fdd65e2a3b56690e9e073040bfb5c6fb7f70432f1` |
| Clamp both axes | `Effects/SpecialOps/AssemblyLine/AssemblyLine.nif`, mesh 1 `Scene Root/FXDummy/FX3/Plane` | Clamp 0; source SHA-256 `8b1d27d3c91816bbf33d765bd680c6ef68090750721d7795bb07a638af24aa78` |
| Replace apply mode | `Cutscene/Demo1/Demo1.nif`, mesh 10 `Scene Root/beam/Editable Mesh` | Apply 0; source SHA-256 `96d6656fa6c7979195b54ce4be90b6ef9469a0b22f3db307f00ccd202e1031e0` |
| Glow input | `Special/Things/ThingStartLocation/ThingStartLocation.nif`, mesh 2 `Scene Root/Object01` | Base+glow slots; source SHA-256 `8cb0ec533d813e90caa8fb8f3bd14587f67a7de01e36d1b68a0a7ee0c107ac1a` |
| Transform descriptor | `Buildings/Campaign/ChaparralAirfield/ChaparralAirfield.nif`, mesh 4 `Scene Root/lights` | Descriptor present; source SHA-256 `3bf31b965e6bd4d04c39537c964389a2d17c6432943bd2006d5bc8d988f2412b`; this example has identity static components, so it is not proof of a static UV mismatch |
| Emissive-only mode | `Effects/Explosions/Temperate/Medium/TemperateMed_01.NIF`, mesh 5 `Scene Root/Editable Mesh` | Lighting 0 with source routing IGNORE; source SHA-256 `8b618ab553f4816728268593107e20dedbaaa63180e1515df21759aadb1bbe95` |
| Authored colors | `Buildings/Campaign/AmmoBunker/AmmoBunker.nif`, mesh 0 `Scene Root/ResouceAmmo` | Authored color array present; source SHA-256 `85c248d97e678d9b95a0c7f753e8b881f64f7d9b6836e3c45c2bcd1b984ec72b`; color-array presence alone is not proof the original used it |

## Interpreting unusual values

Authored alpha can fall outside the expected 0–1 range. `Effects/MortarShot/MortarShot.nif` has a value of -4 and `Effects/TransportUnits/RUSTransportTruckSolid.nif` has a value of 2. The SDK documents the range without enforcing it. The visual effect remains unverified. Material opacity alone should not enable blending when the material specifies explicit alpha flags.

Six of the seven texture transforms have translation (0,0), scale (1,1), rotation 0, method 1 and center (0.5,0.5). The exception is `Effects/Waypoints/WaypointUnpack.nif`, mesh 0 `Scene Root/Arrow01`, SHA-256 `480197c1e7d4439a7ca373609169b37cfccd4d2e4c3077b8e7c5d1f61adafb07`. Its translation is (0,1) with wrap on both axes and trilinear sampling. A whole-period shift can leave a repeating texture visually unchanged. Animation remains untested.

## What to test first

The nearest-filter bunker is the simplest sampling example outside cutscenes and effects. Next, compare replace mode, emissive-only lighting and the two glow-map markers in their actual scenes. No retained mesh required clockwise-only drawing, flat shading or active stencil testing. Every explicit vertex-color setting ignored the authored colors, so the discarded arrays alone cannot explain a lighting difference.
