# Local launch choices and seed

The host accepted explicit choices from the frontend. It rejected changes during the countdown and required choices to be supplied before reset. A failed launch could leave earlier changes in place, so a partial launch could not simply be retried.

Builder's work on map settings tracked how the selected map received the current rules and parameters while retaining its own dimensions, biome, weather and seed. The seed override had no assumed default.

## Results and limits

- The staging integration check and 20 networking unit tests passed. That run preceded additional seed and film-header tests. Earlier compilation failures yielded no runtime evidence.
- The original and v14 comparisons covered 24 launch-setting cases at three precision settings, including countdown rejection. A separate 72-case check covered seed values including zero, one, large values and the maximum permitted value.

These results cover explicit choices. They do not establish the original interface defaults or validate delivery of seed changes over the network. Map settings, player assignment, load tasks and the transition to an interactive battle still needed integration. No Development 10 release was certified.
