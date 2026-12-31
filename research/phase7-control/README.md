# Tutorial AI controls and Stop orders

Tutorials can enable or disable computer control for a kingdom or an individual unit. Disabling a kingdom sends a separate Stop order to each unit. If processing one order changes the group, the next order follows the updated list.

Disabling a unit can succeed even when the unit declines the Stop order. A direct Stop request reports the order’s own result. Rejection ends the request, while a missing command handler can route it to a parent group. Errors halt later orders and preserve changes that already took effect.

## Checks and limits

The 31 cases covered missing units, empty and changing lists, direct and group orders, authorization, rejected commands and cleanup. Two Rust tests compared the order of events, resulting state, command details and return values. They also checked that failures stopped further submissions and released temporary resources.

These checks excluded diagnostic output and the details of command creation outside the observed events. The tests used controlled responses from units and the world. A complete tutorial still needs live unit definitions, group relationships and command handlers, including the unit AI’s Stop behavior. Independent review was separate.
