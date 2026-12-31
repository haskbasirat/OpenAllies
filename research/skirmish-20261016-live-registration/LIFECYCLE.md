# What happens after each saved record loads?

These checks followed each object from a successful read to initialization,
registration and any creation effect. They also covered editor records, which
can follow a different sequence.

If initialization fails, the game issues a map warning before removing the
object. Earlier changes can remain when a later operation fails. A record can
also be replaced during loading, so subsequent steps must use the current
record. The tests report an error if a required object disappears.

## Coverage

The comparison used 106 inputs in the original and v14 releases at three
precision settings, for 636 cases. It checked the order of events, the
selected record and its state after completion or interruption. Cases
included missing objects, replacement records and failures at each required
step.

The tests started after reading the record. They supplied some operations
and used finite map coordinates. They did not verify exact warning text in
different languages, unusual coordinate values, memory allocation failures,
or the combined behavior of successive records in a complete battle.
