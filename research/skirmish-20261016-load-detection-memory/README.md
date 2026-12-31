# What the game remembers about visible objects

These checks covered how the game remembers objects seen by each kingdom
when a map loads. They included gaps in the list of kingdoms, shared fog
of war, creation and removal of sightings, and an example from tutorial02.
The original and v14 releases were checked at three precision settings.

When an object's name was unavailable, the game had already created a
record and written its timestamp. Those earlier changes survived the
failure. Removing a sighting can also require checking whether the unit
is inside a structure or wall. Clearing a nonempty list requires knowing
whether an observer must receive a notification.

Some tests supplied visibility decisions and responses to memory queries.
The tutorial example verified the state at the start of the check.
Names for areas and cameras, wall and settlement cases, notifications to
active observers and complete memory updates remained open. These checks
did not establish full map loading or multiplayer behavior.
