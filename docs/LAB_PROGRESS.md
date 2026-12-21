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
| export_wav | {recording,byte_offset?} | {byte_offset,total_bytes,bytes} with up to 65,536 WAV file bytes |
| projects | {} | Sorted project IDs (IdList). Pass an ID to project_get to reopen an edit. |
| project_create | {} | {project,clips} |
| project_get | {project} | {project,clips} |
| project_save | {project,clips} | validated project saved atomically |
| project_split | {project,index,frame} zero-based clip index and absolute frame | updated project |
| project_render (60 s) | {project,fx?,robot?,lofi?,echo?,reverb?} | {recording} referencing a new mixdown |
| ab_test_create | {transitions,settings_a,settings_b} | {test} |
| ab_test_audio | {test,choice,offset?} | {samples,offset,total} for current blind side |
| ab_test_vote | {test,choice} | {completed,total,next} |
| ab_test_results | {test} | progress until finished, then votes, transitions and settings |

For WAV export, use the recording ID from record_stop or project_render. Start at byte_offset 0 and append each bytes array as Uint8Array to the client-selected destination. Advance by bytes.length until the offset equals total_bytes. Offsets here count bytes, not stereo frames. A client can resume from any byte before EOF. The engine never accepts a destination path.

Each clip holds recording, track (0–31), start on the timeline, offset into the recording, frames, linear gain (0–4), fade_in and fade_out lengths. Adjust offset and frames to trim, change start to move and reuse a recording for repeated samples. Both fade lengths default conceptually to zero and must be sent explicitly. Split outside fade regions to preserve the existing envelope. A project supports 256 clips and one hour. Overlaps mix additively with final saturation to 16 bits. Save accepts the entire clip list. Keep the project ID in client state.

The shared client exports exportWav from @amp/api. Pass {recording, byte_offset?} and iterate with for await. Each result has bytes as Uint8Array, byte_offset and total_bytes. Await the destination write before requesting the next chunk. Save byte_offset + bytes.length after each successful write to resume. Breaking the loop stops further reads.

Optional project_render reverb takes {decay_ms,mix}. A stereo room effect follows echo. Choose 100–5000 whole milliseconds for the nominal 60 dB decay and a wet mix from 0 to 1. The render adds decay_ms after the last echo. Omission or mix 0 bypasses the effect without adding frames.

Optional project_render robot takes {hz,mix}. It applies ring modulation after EQ and filtering. Both channels use the same cosine oscillator at 20–2000 whole Hz, aligned to project frame zero. Set mix from 0 (dry) to 1 (fully modulated). Omit robot to bypass it.

Optional project_render lofi takes {bits,hold_frames}. It rounds each channel to 2–16 bits and holds the stereo pair for 1–48 frames, starting at frame zero of the project. The output remains 48 kHz stereo PCM. Lo-fi follows robot and precedes echo. Omit lofi to bypass it.

Optional project_render echo takes {delay_ms,decay,repeats}. Delay is 1–2000 whole milliseconds, decay is a linear multiplier from 0 to 1, and repeats is 1–8. Each stereo repeat uses the previous gain times decay. The mixdown includes the full delay tail, even after the last clip. Echo follows EQ and filtering, before saturation. Omit echo for unchanged duration.

Optional project_render fx applies three-band EQ and a low-pass or high-pass filter to the stereo mix before final saturation. The processor keeps channel state across blocks. Use the same settings as listening tests below. Omit fx for bypass. The source recordings and saved edit stay unchanged.

For listening tests pass 1–256 existing recording IDs in transitions. Processing settings accept eq_db (three values from −24 to +12) and filter (−1 low-pass through zero bypass to +1 high-pass). Stem changes require separated material and are rejected. Request a and b separately for each trial. The engine randomizes side assignment per trial and applies that mapping to both PCM and votes. Only the final result reveals which settings won. A valid audio read from each side is required before voting. The engine cannot confirm a listener actually played the PCM. To stream successive packets, increment offset by half the number of returned samples until it reaches total.
