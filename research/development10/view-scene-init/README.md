# Development 10 · Scene lighting and textures

The team checked the starting scene, surface textures and directional light. It verified the direction of the light separately from the camera and covered both new scenes and scenes that already had a texture effect.

The reference set comprised 51 scene cases, 72 position and direction calculations and 18 checks of initial values. That made **282 runs** across the original game and v14, with three precision settings.

All three focused tests passed after the starting values in one test were corrected. They compared 39 scene cases and all 72 numerical cases. The other 12 scene cases recorded interruptions in the reference games only. The tests did not establish that lighting and textures displayed correctly on screen or remained correct after reloading a scene.

## References and license boundary

Public Niftools documentation provided terminology only. See [ApplyMode](https://www.niftools.org/nifxml/ApplyMode.html), [TexFilterMode](https://www.niftools.org/nifxml/TexFilterMode.html), [TexClampMode](https://www.niftools.org/nifxml/TexClampMode.html) and [TextureType](https://www.niftools.org/nifxml/TextureType.html).

The local Gamebryo documentation was consulted for conceptual texturing terminology only. No vendor engine implementation, headers or SDK binaries were copied, integrated or executed.
