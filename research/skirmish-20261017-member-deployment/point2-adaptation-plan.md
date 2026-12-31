# Plan for checking headquarters placement

17 October 2026

The US infantry headquarters has a deployment coordinate written as 1.5.0. The goal was to read this particular kind of coordinate as the original game does, while keeping single numbers and three-dimensional coordinates subject to the same checks as before.

The plan covered ordinary decimal coordinates, extra decimal points and invalid values. It called for comparisons in the original game and v14 under three arithmetic settings, followed by another check of installed unit data and campaign exports.

See the [follow-up results](POINT2-README.md) for what passed and which unusual values remain unsupported.
