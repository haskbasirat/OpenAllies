# Material checks to prioritize

These checks are proposals. The [material census](corpus-summary.md) identifies examples in the original game data. The [reference review](README.md) describes the SDK documentation and license limits. Comparisons with shipped assets require a local copy of the original game.

## First priority — sampling

The retained meshes include one bunker mesh using nearest filtering, 821 meshes using bilinear filtering without mipmaps and 941 clamping both axes. These examples offer visible tests of settings the ordinary preview currently drops.

- Compare all four edge-handling combinations and six filter choices. A 2×2 image with distinct colors and known mip levels can show edge behavior, magnification and minification.
- Test missing textures, UV sets 0 and 1, and a requested set outside the available range. Check that switching materials clears the previous sampler settings.
- Compare both transform methods using identity, translation, uneven and negative scale, an off-center pivot and rotation. Check changes over time. A full-period shift can look identical when a texture repeats. The precision limits recorded in `docs/NATIVE-PORT-RULES.md` leave exact results for nonzero rotations unconfirmed.

## Color, lighting and transparency

Compare replace, decal and modulate with and without a base texture. Vary team color, diffuse tint and opacity separately. Include glow, ordered decals, empty decal slots and a fallback when no more textures can be applied. Compare color and alpha separately.

Use a multicolored triangle to distinguish ignored vertex colors from emission or ambient and diffuse tint. Compare emissive-only and full lighting, missing color data and adjacent faces with flat and smooth shading. The ordinary preview supplies a white material multiplier (`loading.rs:362`), so a double tint needs independent evidence.

## Face visibility and inheritance

Test front- and back-facing triangles across all four draw modes with stencil on and off. The default face mode remains uncertain. Check stencil comparisons, masks and outcomes for failure, depth failure and success separately.

Check a parent, child, grandchild and sibling with different texture settings. A child override should leave empty slots empty. Compare the results after adding or removing properties, editing them and moving a subtree. Keep team-color changes separate.

## Earlier checks to retain

| Evidence | Coverage | Still unverified |
| --- | --- | --- |
| Phase 5 alpha and depth | 532 alpha states and 32 ordinary depth states, zero-threshold tests, `ONE/SRC_ALPHA`, strict cutout, writable and read-only depth | W-buffering, driver-specific behavior, full lighting and framebuffer alpha |
| Phase 2 replacement color (RepColor) | Six active, inactive and missing-input cases, base and diffuse ordering, mask direction | Optional maps, color rounding and final pixels |
| Phase 6 transparency | 1,056 sorting and submission cases at 24-, 53- and 64-bit precision plus 22 queue cases, including ties and the no-sort setting | Live traversal, rendering precision during play, animated bounds and dynamic changes |
| Model inventory | Original and converted hashes, mesh identity, inherited alpha and depth, team and shadow tags, static centers | General material behavior and live updates |

Depth writes with testing disabled still need evidence from both depth and visible pixels. Destination-alpha blending remains unsupported by the opaque viewport.

Record proposed metadata checks separately from release assets. Include apply mode, maps and UV sets, sampling and transforms, lighting, shading and face visibility. Keep original hashes and property ownership so later comparisons can distinguish inherited values from changes during play.
