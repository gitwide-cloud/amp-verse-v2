# DJ playback follow-up

The planner now limits a fade to half the incoming audio remaining after its cue. The mixer independently enforces this against decoded frames at the current playback rate, including cases where metadata overstates the duration. DJ⚡Ai retries failed preloads two seconds after a handoff, without consuming another playlist entry. A manual takeover cancels pending retries.

Local Windows verification on the 8f9cb31 baseline plus this patch used `cargo test --locked -p amp-dj -p amp-dj-ai`. All 10 DJ and 10 DJ⚡Ai tests passed, including three new regressions covering short clips, a double-speed deck and a failed preload. No API changes.

Real headphones, hardware latency and controller behavior remain unverified. Clips shorter than a control cycle can still finish between automation ticks. Advanced scratch and broadcast features remain outside this change.
