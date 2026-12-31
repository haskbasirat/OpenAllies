# Reading DDS, TGA and PNG textures

17 October 2026

The comparison covered 165 cases in each of the original game and v14, for 330 runs. All accepted cases matched on image format, dimensions and the space needed for each level of detail. OpenAllies also rejected the same five invalid DDS header forms.

| Format | Checked | Still unverified |
| --- | --- | --- |
| DDS | DXT1, DXT3, DXT5 and 32-bit RGB | 16-bit and 24-bit images |
| TGA | Uncompressed and compressed 24-bit and 32-bit true color | Palettes and other color depths |
| PNG | 8-bit grayscale and RGB, with or without transparency | Interlaced, 16-bit and palette images |

A separate test covered damaged, incomplete and oversized files. The checks did not establish that both games handle every interrupted read or memory shortage the same way. Resizing and displaying the textures in a running game were outside the scope of this work.
