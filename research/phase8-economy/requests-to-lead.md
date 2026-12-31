# Phase 8 economy and construction

## What the review established

In rounds 2 and 3, the economy team consolidated scores, kill credit and construction, research and production counts. Combat and economy share one commander experience balance. The project lead confirmed that the commander's faction supplies the maximum.

The saved kingdom sections labeled “strategic” and “tactical” contain statistics. Restoring a game requires matching those records to kingdoms and definitions, applying saved properties and starting statistics tracking for the world. The restoration team also owns recovery of individual recruitment entries.

Construction and upgrade completion update the economy and statistics. Round 4 clarified that a disabled building changing owners must clear its queue before reactivation. Its available commands and settlement state then need to reflect the new owner.

## Test coverage

The test sets covered 24-, 53- and 64-bit precision, with 53 bits as the game default. The review corrected three instances of tests reading missing input values. Only the construction-completion test data changed, removing 57 invalid cases. Upgrade completion now rejects a missing upgrade definition.

## Remaining integration

- Apply kingdom and team restrictions to building and technology choices.
- Coordinate property changes, resource updates, recruitment and statistics when ownership changes.
- Verify placement, settlement membership, replacement of upgraded buildings and transfer of their state in a live world.
- Connect world startup, saved statistics and scheduled updates to the full kingdom and actor lists.
- Complete AI notifications, messages, triggers and victory checks.

The review introduced no new dependencies.
