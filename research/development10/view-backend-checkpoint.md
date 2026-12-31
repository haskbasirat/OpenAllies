# Development 10 · Battlefield graphics checks

The team checked that terrain, models, lighting and selection stayed aligned when the camera or map changed. The same object should appear only once, and a selection from an earlier scene should no longer be valid.

- Nine selected client tests passed. Separate checks for the scene position, data transfer and scene lifetime also passed.
- A graphics test without a window passed for object selection and display order. All three shaders passed validation.
- All six focused model and display checks passed, as did all three pending-effect checks. Three checks also confirmed the default model orientation.

The tests covered different stages of development. The full client run predated the final terrain changes. Material highlights, gloss, shadows and some model variations still differed. The team had not verified a complete fullscreen battle or every effect requested during loading.
