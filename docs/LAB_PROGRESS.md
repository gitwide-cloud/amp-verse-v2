# Lab editor and blind listening

All methods below allow LocalUi only. Timeout is 5 seconds unless marked. Audio is interleaved stereo signed 16-bit PCM at 48 kHz. Positions and lengths count stereo frames. The editor references recordings by ID and never modifies source files.

| Method | Input | Output |
| --- | --- | --- |
| record_start | {} | {recording} |
| push_pcm | {samples} up to 48,000 frames | null |
| record_stop | {} | {recording} |
| recordings | {} | recording IDs |
| timeline (60 s) | {recording} | {frames,rate,channels,peaks} |
| read_audio | {recording,offset?} | {samples,offset,total} up to one second |
| projects | {} | Sorted project IDs (IdList). Pass an ID to project_get to reopen an edit. |
| project_create | {} | {project,clips} |
| project_get | {project} | {project,clips} |
| project_save | {project,clips} | validated project saved atomically |
| project_split | {project,index,frame} zero-based clip index and absolute frame | updated project |
| project_render (60 s) | {project,fx?} | {recording} referencing a new mixdown |
| ab_test_create | {transitions,settings_a,settings_b} | {test} |
| ab_test_audio | {test,choice,offset?} | {samples,offset,total} for current blind side |
| ab_test_vote | {test,choice} | {completed,total,next} |
| ab_test_results | {test} | progress until finished, then votes, transitions and settings |

Each clip holds recording, track (0–31), start on the timeline, offset into the recording, frames, linear gain (0–4), fade_in and fade_out lengths. Adjust offset and frames to trim, change start to move and reuse a recording for repeated samples. Both fade lengths default conceptually to zero and must be sent explicitly. Split outside fade regions to preserve the existing envelope. A project supports 256 clips and one hour. Overlaps mix additively with final saturation to 16 bits. Save accepts the entire clip list. Keep the project ID in client state.

Optional project_render fx applies three-band EQ and a low-pass or high-pass filter to the stereo mix before final saturation. The processor keeps channel state across blocks. Use the same settings as listening tests below. Omit fx for bypass. The source recordings and saved edit stay unchanged.

For listening tests pass 1–256 existing recording IDs in transitions. Processing settings accept eq_db (three values from −24 to +12) and filter (−1 low-pass through zero bypass to +1 high-pass). Stem changes require separated material and are rejected. Request a and b separately for each trial. The engine randomizes side assignment per trial and applies that mapping to both PCM and votes. Only the final result reveals which settings won. A valid audio read from each side is required before voting. The engine cannot confirm a listener actually played the PCM. To stream successive packets, increment offset by half the number of returned samples until it reaches total.
