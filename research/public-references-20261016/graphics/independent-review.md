# Independent review of texture setting preservation

The reviewer accepted the results for seven materials from three original
NIF 10.1.0.0 files. Six materials had base texture settings and one had
none. The converted results matched all seven. The original files stayed
unchanged.

The comparison found no other differences in shape, position, texture
coordinates, bounds or material properties. All three focused tests passed.
Older files retained missing settings, unfamiliar values were preserved and
incomplete settings were rejected. A separate example without a linked
texture used synthetic data.

All 18 selected Niflib and NifSkope reference files and the author's evidence
matched their recorded checksums. The review used these projects as
references only. Their software was neither run nor incorporated. See the
[project references and license notes](README.md).

The viewer did not yet apply the retained information. The results do not
establish how filtering, texture edges, animation or camera-facing objects
look in a running game. They cover only the three models reviewed. The
reviewer changed no production file, asset, cache or release.
