# Phase 8 simulation timing

Timing agent · Rounds 1–2

The main integration question was how to keep game time and order
delivery consistent when the display frame rate changes.

## Timing and orders

- A displayed frame supplies the current time. The simulation decides which
  updates are due. Using the duration of each rendered frame to advance the
  world directly would change the schedule.
- The host processes accepted requests in client order. Clients replay the
  resulting history. Recorded games apply orders before the associated
  world update.
- Speed changes respect separate game and replay limits. Both speed
  calculations produced identical stored values in every checked case.
  Changes to speed and the frozen state belong in the synchronization log.
- The world can queue object removal. This superseded the earlier note
  that the operation was unavailable.

## Precision findings

The second round recommended 53-bit precision for the simulation and
24-bit precision for presentation. Different settings changed the order
of world and network updates. The [precision review](fpu-precision.md)
records the remaining uncertainty and the assumptions for turning units.

Of 522 AI angle results, 122 differed in their least significant digits
before rounding. Every difference was within one double-precision rounding
step. All values matched when stored as single precision. These results
support the stored values only.

## Integration still needed

The client needed to use the simulation clock and report speed changes
to players. The session needed to connect order delivery, network timing,
heartbeat and backup handling. The warning about remaining human opponents
and the timing display were presentation tasks with no effect on game state.

The [orders and multiplayer notes](../phase8-orders/requests-to-lead.md)
record the later local join and synchronization checks.
