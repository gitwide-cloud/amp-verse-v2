# DJ⚡Ai planner sources

The shared policy crate in this workspace is from gitwide-cloud/amp-verse at 0312c7751c4af41de83697e278581619bbdf7c0e (MIT).

- crates/amp-dj-policy/src/lib.rs supplies pair_cost and key_code. energy.rs supplies style_energy_target. transition.rs supplies plan_transition and fallback decisions.
- crates/amp-core/src/dj_logic.rs groups the v1 scheduling modules. src/planner.rs adapts the source-time tail and lead margins from crates/amp-core/src/mix_schedule.rs (launch_before_exit) and the TrackTiming snapshot in crates/amp-core/src/transition_plan.rs to the Genius JSON fields. The original Rust modules and tests are retained in the Library data crate.

For each position, compare waiting requests with the next playlist song. Preserve playlist order and request order on equal request scores. Host play-next takes priority. This is a display of three successive choices, without look-ahead optimization. The planner uses measured downbeats and ranked mix points. It falls back to a shorter fade while only Quick is available. Future songs with no duration use a 180-second estimate until deck load.
