# Automatic AI players in a local game

The host checked 25 available profiles, assigned matching profiles without regard to letter case and gave players unique names. With the accepted `GER_Art_Map` settings, six comparisons produced one human in `kingdom_0` and one automatic AI player in `kingdom_1`.

## Coverage

- `native-implicit.json` contains 60 cases across the original and v14 at three precision settings. They include ordinary and special selection, disabled and independent players, known and missing profiles, and duplicate names.
- An earlier input error tested only missing profiles. That run could not establish successful profile matching.
- A separate check covered 18 empty-string cases. Earlier setup failures were corrected before the accepted run.
- `native-name-format.json` covers 360 formatting cases. Supported formats combine a string and a signed 32-bit integer, or use a literal percent sign. Unsupported widths and conversions produce errors. A null character ends the input. The comparisons included UTF-16 surrogate pairs.

The recorded build passed 29 networking tests and five Windows tests with installed data. The checks covered player setup only. They did not establish a live map load, an active AI controller, a playable battle or internet connectivity.
