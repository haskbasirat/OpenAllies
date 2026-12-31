ORIGINAL ANGLE TABLES AND ROTATION

Use aa-trig to look up a sine or cosine, rotate an XY vector or measure
the signed angle between two directions. Supply binary32 values as bits
and choose the arithmetic precision explicitly.

LOOKUP AND ROTATION

lookup_cos and lookup_sin wrap the angle and select one of 4,096 entries
without interpolation. Both tables are built into the library and require
no user cache. rotate accepts a clockwise flag and returns the X and Y
components rounded separately.

At 24-bit precision, rounding a small negative angle can produce index
4,096. The lookup returns InvalidLookupIndex in that case. Nonfinite inputs
and angles outside the supported signed 32-bit conversion range also fail.

SIGNED ANGLE

signed_angle returns a binary32 result. Use signed_angle_extended to retain
additional precision for later calculations. Both functions take an explicit
precision_exception_pending flag. It can change the result at 24 or 64
bits of precision. At 53 bits the flag has no effect on the angle.

On x86-64 the calculation preserves the caller's floating-point state.
Other architectures use portable arithmetic. Some low bits can differ
between platforms. Check the rounded result used by the simulation when
comparing platforms.

TESTS AND LIMITATIONS

The local test fixture native-trig-vectors.json covers 1,452 lookups, 168 angles and 480 rotations.
Two lookups and eight rotations fall outside the table and must return an
error. The angle tests also check precision status and hardware results.
See research/phase4-trig and research/phase4-trig-angle for coverage.

These cases cover individual operations. They cannot establish identical
results on every CPU or guarantee multiplayer synchronization. Movement
also needs command routing, pathfinding, collision, scheduling and position
updates.
