# Development 10 · Battlefield display

This check covered how a battlefield should look after one object replaces another. The replacement should use its own model, colors and visibility. Clicking the scene should select the visible object, and a removed object should no longer appear at its old location.

The client passed compilation checks. The reference comparison included 228 cases for deciding which objects should appear. Only ordinary units in their default state were covered by the model checks. Construction, special stances, appearances remembered through fog of war and some changes of terrain type remained unresolved.

The team did not run a new graphics or fullscreen test here. Selecting a preview object did not demonstrate that the player could issue orders in a battle.
