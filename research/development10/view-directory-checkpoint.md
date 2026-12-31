# Development 10 · Objects appearing in a scene

These checks covered which objects should appear on the map and which should remain absent. A request to show nothing should leave an existing view intact. A failed attempt to create a new view should not present it as ready.

The reference comparison covered **228 cases**, including all 25 supported creation choices, failed starts and repeated requests. Three selected client tests passed for object choice, model selection and detection of an expired scene.

Changes to construction state, appearance, terrain or model type still needed broader testing. The checks did not exercise a complete graphics session or a playable battle.
