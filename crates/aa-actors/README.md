# aa-actors

Use `aa-actors` to manage object identities, construct base objects and
run component lifecycle callbacks. A complete spawn also needs world state,
placement, owner assignment and deployment services.

## Object identities

`IdentityRegistry<T>` holds caller-supplied state for actors and other game
objects. Use `get_actor` when the entry must be an actor. It checks the
classification supplied at registration, independently of the object's name.

- `allocate` allows up to 32,768 live entries and searches slots 1 through
  65,535 from the current cursor, wrapping to 1. `register_saved` accepts a
  saved identity without applying the normal allocation cap.
- An `ActorId` identifies a slot and its generation. Removal advances the
  generation and leaves the returned entry's old ID intact. Stale handles
  fail lookup, but a 16-bit generation can wrap and allow an old ID to match
  again. Use `swap_identities` to exchange IDs and `iter` for slot order.
- A checkpoint preserves allocation state and occupied entries.
  `from_checkpoint` checks registry invariants only. World relationships,
  component payload validation and RSG decoding are separate responsibilities.

Use `ActorId::from_raw` and `ActorId::raw` with known game object handles
(GTIDs). Map definition IDs and renderer indices have different meanings.
A movement selector is a UTF-16 string. Resolve aliases, identity and
permission in the order handler. Parsing a decimal or hexadecimal number
from the selector can identify the wrong object.

## Construction and components

`creation::construct` needs the definition identity and flags, creation
record, world time, shared random stream and arithmetic precision. It handles
axis locks, random facing, direction checks and 2D or 3D normalization.
The 2,048 possible random directions depend on startup precision, which can
differ from the current simulation precision. `initialize_identity` then
handles new or saved IDs. These steps alone do not create a derived actor,
place it in the world or publish it.

Store `Components<T>` in the registry and provide the definition mask,
actor state and component factories. The caller supplies the 31-slot
component table's contents, including Body, Mover and Mind where applicable.
This API does not infer values from TGI data.

1. `assemble_initial` considers Construction first and Mind last, validates
   dependencies and sends a construction notification. Mind has its own
   selection condition. A factory may return an empty slot where allowed.
   The result lists installed slots in creation order for initial assembly.
2. `validate` checks the requirements of each present component. It stops at
   the first missing dependency and rejects invalid requirement values.
3. For a new object, call `init_create` after base, owner, stance and
   nested-actor setup. It visits components in ascending slot order.
   For an existing object, call `init_existing` after spatial and required
   object setup. It handles Mind last in its first pass, then visits the
   table in ascending order before later owner, state and ability work.
4. `post_create` forwards the record and flag after base setup and before
   owner and city notifications.

Callbacks can change state that subsequent steps will read. A failure
leaves prior changes in place. Do not retry a partial spawn automatically.
Construction assumes successful allocation.

## Tests

The full suite needs local test fixtures that are excluded from Git.
Run `cargo test -p aa-actors` and
`cargo clippy -p aa-actors --all-targets -- -D warnings`. The registry and
creation checks cover 33 registry transitions, 85 component scenarios,
31 component types, 282 base construction and identity cases, and 6,144
startup direction vectors. They leave original game files and profiles
unchanged. See `research/phase4-actors/README.txt` and
`research/phase5-actors/README.txt` for the scope of these checks.
