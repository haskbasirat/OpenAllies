# Simulation and display precision

Phase 8 timing agent · Movement and AI use the same simulation policy.

In the `host_third_rate` timing test, the order of network and world
updates diverged within 40 frames when the simulation used 24-bit precision.
The 53-bit and 64-bit runs agreed on that comparison. The test showed why
precision matters, but it could not choose between those two settings.

## Recommended settings at this checkpoint

| Work | Precision | Confidence |
| --- | --- | --- |
| World updates, scheduled events, network timing and accepted speed changes | 53-bit, round to nearest | Working recommendation for the simulation thread |
| Rendering, interpolation and interface updates | 24-bit, round to nearest | Expected on the display thread |
| Initial world creation and speed changes initiated from the interface | Dependent on the thread handling the request | Still unconfirmed |

The earlier proposal to use 24-bit precision throughout assumed that
rendering and simulation shared the same settings. They run on separate
threads. The recommendation still depended on the operating system's
starting settings for a new thread and whether AI work kept those settings.

## Checks and limits

- All 3,132 power calculations left the caller's precision unchanged.
  The checks included both calculation variants at 24, 53 and 64 bits.
- The movement and AI checks assumed the inexact result flag was set during
  normal updates. Converting elapsed time to seconds usually sets it before
  movement starts. An exactly representable first timestamp is a possible
  exception.
- The timing checks covered basic arithmetic, comparisons and rounding.
  Some tests for angles and powers were limited to double precision.
  They could not establish every digit of an extended-precision result or
  independently confirm when the inexact result flag changed.

This review did not run the original game. Confirmation on Intel and AMD
systems at two game speeds remained open. The [timing notes](requests-to-lead.md)
describe the observed effect on AI angle calculations.
