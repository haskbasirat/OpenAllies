# aa-heightfield

`Heightfield::sample_nearest` returns the closest terrain sample.
`Heightfield::sample_interpolated` accepts an explicit precision and
handles nearest, single-axis average and interpolated queries.

Both functions return `aa_numeric::Binary`. Keep this value until the caller
needs to store the result. Converting it to `f32` early loses precision.

## Loading a grid

Give `binding` the world extents and the authored resolution setting.
It validates dimensions and counts before allocation and loads version 1
height chunks without rounding. It retains limits, defaults, per-sample
flags, the source SHA-256 and unread trailing data.

Choose the base and overlay layers explicitly. Use the game's heightfield
data for gameplay. Rounded preview JSON and renderer geometry cannot supply
the required precision. Version 0 needs a world-dependent flag rebuild and
remains unsupported.

## Limits and tests

Samples must be finite and coordinates must fit the supported integer range.
Invalid storage, nonfinite arithmetic and coordinate overflow return errors.
Interpolation requires nonzero cell size. Nearest sampling ignores cell size.

The sampling checks are documented in `research/phase5-heightfield/README.md`.
See `research/phase6-spatial/README.txt` for grid construction, map loading
and sampling tests.
