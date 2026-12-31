# Correction to the multiplayer order count

17 October 2026

The original game and v14 both register **358 order types**. The earlier count of 357 missed the request that acknowledges the order version. This shifted the identifiers of later orders and made those messages incompatible with the original game.

The corrected list puts the missing request at position 323, counting from zero. Earlier entries keep their identifiers. The 357 existing orders keep their behavior.

Across 324 checks, the acknowledgement carried no additional data, whether or not the administrator was active. These checks covered registration and message formatting. They did not establish that a full network match worked.

The earlier [multiplayer notes](historical-357/research/phase8-orders/requests-to-lead.md) are retained for historical context.
