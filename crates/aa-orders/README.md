# aa-orders

Use `aa-orders` to read and write game orders, dispatch them in sequence
and manage packet history. A request asks the host to authorize an action.
A decree is an accepted order for execution. **Decoding a request grants
no authority to execute it.** The host supplies permissions, scheduling,
game data and gameplay or lobby callbacks.

## Choose a decoder

| API | Coverage |
| --- | --- |
| `payload::decode` and `payload::encode` | Typed `Field` lists for all 358 registered descriptors. Supply game data through `SchemaContext` and resolve references with `Resolver`. |
| `commands::decode_payload` | Selected commands, actor commands, player changes and movement. The remaining 350 descriptors return an error. |
| `native::decode_payload` | Movement requests and decrees only. Other descriptors return `UnsupportedNativeDescriptor`. |

Use `native::registry()` to register the descriptors in `native::DESCRIPTORS`.
Some names occur more than once. Identify each order by index. An unknown
payload cannot safely be skipped because its length is unknown.

| Order | Request index | Decree index |
| --- | --- | --- |
| Move | 47 | 66 |
| Selected actors | 84 | 86 |
| Single actor | 85 | 87 |
| Set player | 320 | 298 |

`OrderVersionAckRequest` at index 323 is a direct acknowledgement handled
by `version_ack`. It has no request/decree `Shape`. Older tables that
omitted it assigned incorrect indices to the following entries.

Use `payload::reserialize` for request-to-decree conversion. The `flow`
module handles checks, decree and mirror writes, synchronization entries
and calls to the host. Payload coverage alone does not establish that all
corresponding gameplay actions are implemented.

## Commands and players

Pass `RegistrySizes` for the current command, object, parameter,
parameter-set and extra registries. Use `DecodeBudget` to limit parameter
entries. Resolve registry indices against those same registries and verify
the object type before delivery. A null parameter-set definition cannot
supply an object. Negative counts read no entries and round-trip unchanged.

`CommandWire` preserves optional fields, both booleans, scalar and vector
values and presence flags, including the flag that has no separate field.
`CommandWire::encode` and `ActorCommandWire::encode` use `WireWriter` at an
explicit `Position`. The caller supplies packet headers and sends the
packet. An `ActorSlotReference` selects an occupied slot of the required
type without checking a generation. Keep it distinct from a full object ID.

- `process_actor` checks permission, tests the linked actor identity,
  prepares the group when needed and delivers the command. The permission
  callback can replace the resolved command.
- `process_selected` checks the player's selection and calls the host to
  inspect the first actor and default command. The host receives the whole
  selection and handles distribution, formation offsets and routes.
- `process_set_player` looks up the ID and film mode in list order. The
  authorizing admin rejects a different ordering client before changing a
  live player's state. A live player updates the client's associated player
  and then the current player. A film player updates only the current
  player. A missing live player clears the current player. A missing film
  player stops playback before setting the abort flag.

## Movement

`MoveOrder` preserves the entire UTF-16 selector, including embedded NULs
and unpaired surrogates. Resolve it through the actor and alias services.
Parsing the selector as a numeric ID can choose the wrong actor. Movement
uses the first two destination values as XY. The third value round-trips
unchanged and has no assigned gameplay meaning here.

Call `native::process_move` for an accepted movement decree at the time
chosen by the scheduler. Its `MoveContext` checks global permission,
resolves the actor, checks command type 5 and delivers the destination.
Delivery alone does not confirm that an actor accepted or completed the
move. Other selection and right-click commands may use different payloads.

## Packet dispatch and history

1. Create a `History` with the retained index and required capacity. Store
   a packet with `put(index, Some(Packet::new(bytes)?))`. `None` means no
   packet. `[5]` is a present packet with an empty body.
2. Use the game registry or supply names to `Registry::new` in registration
   order. `registry_bits` and `read_possibility` support 1 through 65,536
   possibilities. That range applies to the packet format.
3. When the scheduler requests it, call
   `consume_next(&mut history, &mut client_state, decode_callback)`.
   The callback can use
   `dispatch(packet, resume, &registry, diagnostics, &mut gate, handler)`.
   Dispatch runs sequentially. If both `Gate` flags are true, dispatch stops
   after reading the next descriptor and before running its handler.
4. After success, including a stop through `Gate`, the client rechecks
   the current history index, resets resume and scratch state, and advances.
   A callback may change the current index or history. Consuming a packet
   leaves it in history. Retire old entries explicitly in increasing order.

Use `Cursor::for_packet` to check padding, body bounds and resume position.
`with_bounds` gives the caller control of the available range.
`Cursor::read_uint` accepts widths from 0 through 32. Keep the supplied
cursor and writer together, since a generic bit reader can misinterpret
fields spanning multiple bytes.

`History` accepts non-power-of-two capacities and grows as needed.
Re-extending a shortened window clears stale entries. Retirement past the
end leaves an empty window. The caller sets retention and memory budgets.
The history API does not impose a 1,000-packet host policy.

## Networking and failures

`net::transport` handles datagram sequencing, acknowledgements and round-trip
time. `net::sync` computes the synchronization hash. `net::admin` and
`net::seams` support order streams, history, host execution, client replay,
film playback and recording. The runtime still supplies a session and
tick driver.

Malformed padding, truncated data, invalid indices, backward retirement,
index exhaustion and allocation failures return errors. `NoProgress`
means the handler ran once without consuming input. Calls can change
state before reporting an error. **Do not automatically retry a partial
batch.** Diagnostic events report observations only. Callers own recovery
from external side effects and resource exhaustion.

## Tests

The full suite needs local packet fixtures excluded from Git.
Run `cargo test -p aa-orders` and
`cargo clippy -p aa-orders --all-targets -- -D warnings` at the workspace
root. The tests leave game files, existing releases and profiles unchanged.

- The packet checks cover 891 cursor cases, 15 registry widths, 14 dispatch
  scenarios, seven history sequences and eight client scenarios. Synthetic
  handlers verify field values, cursor positions, order and diagnostics.
  They do not exercise actual gameplay effects. Additional cases cover
  invalid input and partial errors.
- Three mixed packets test player changes followed by actor or selected
  commands, including an empty selection. Movement tests check the separate
  request and decree paths.
- `tests/order_traces.rs` and `tests/order_flow.rs` check payloads and
  processing. The network tests in `tests/net_transport.rs`,
  `tests/net_sync.rs` and `tests/net_lockstep.rs` cover transport,
  synchronization and lockstep integration.

Further test records are in `research/phase4-orders/README.txt`,
`research/phase5-orders/README.txt`, `research/phase8-orders/README.txt`
and `research/phase8-net/README.txt`. See
`research/skirmish-20261017-order-registry-correction/README.md` for the
descriptor index correction.
