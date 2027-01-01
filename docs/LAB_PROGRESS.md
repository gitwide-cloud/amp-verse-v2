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
| export_wav | {recording,byte_offset?,start_frame?,frames?} | {byte_offset,total_bytes,bytes} with up to 65,536 WAV file bytes |
| projects | {} | Sorted project IDs (IdList). Pass an ID to project_get to reopen an edit. |
| project_create | {} | {project,clips} |
| project_get | {project} | {project,clips} |
| project_save | {project,clips} | validated project saved atomically |
| project_split | {project,index,frame} zero-based clip index and absolute frame | updated project |
| project_from_stems | {vocals,drums,bass,melody} as aligned recording IDs | Four-track project |
| project_read | {project,offset,fx?} | {samples,offset,total} previews up to 48000 stereo frames from the frame offset, with the same EQ and filter as render. No recording is created. |
| project_render (60 s) | {project,fx?,auto_tune?,robot?,lofi?,echo?,reverb?,start_frame?,end_frame?} | {recording} referencing a new mixdown; with start_frame and end_frame (both, end after start) only that part of the timeline is rendered |
| ab_test_create | {transitions,settings_a,settings_b} | {test} |
| ab_test_audio | {test,choice,offset?} | {samples,offset,total} for current blind side |
| ab_test_vote | {test,choice} | {completed,total,next} |
| ab_test_results | {test} | progress until finished, then votes, transitions and settings |

### Android imports

The host accepts only a selected Library song ID for `import_song`. The Lab add-on needs `library.read`. A server song is downloaded through the regular offline flow. Its verified copy remains in Library until removed. The Android host passes the file through the same private inbox and read-only descriptor as `import_download`. Neither the original nor the staging file is needed for later playback of the imported WAV.

The synthetic fixture in `crates/engines/lab/src/voice-fixture.mp4` is 3.4 seconds of mono 48 kHz 440 Hz AAC, black 16×16 video, one subtitle and a timecode data stream. The audio is track two. The test opens it as an M4A, removes the source and checks the recording after reopening Lab.

To export a raw clip, pass both start_frame and frames on every request. These are the selected clip’s source offset and length in 48 kHz stereo frames. The range must be nonempty and contained in the recording. Each ranged response echoes start_frame and frames. The client checks this before writing to avoid exporting the entire source on older Lab versions. Offsets in bytes count from the beginning of the new WAV header. To include gain, effects or fades, render the project first.

For WAV export, use the recording ID from record_stop or project_render. Start at byte_offset 0 and append each bytes array as Uint8Array to the client-selected destination. Advance by bytes.length until the offset equals total_bytes. Offsets here count bytes, not stereo frames. A client can resume from any byte before EOF. The engine never accepts a destination path.

Each clip holds recording, track (0–31), start on the timeline, offset into the recording, frames, linear gain (0–4), fade_in and fade_out lengths. Adjust offset and frames to trim, change start to move and reuse a recording for repeated samples. Both fade lengths default conceptually to zero and must be sent explicitly. Split outside fade regions to preserve the existing envelope. A project supports 256 clips and one hour. Overlaps mix additively with final saturation to 16 bits. Save accepts the entire clip list. Keep the project ID in client state.

The shared client exports exportWav from @amp/api. Pass {recording, byte_offset?} and iterate with for await. Each result has bytes as Uint8Array, byte_offset and total_bytes. Await the destination write before requesting the next chunk. Save byte_offset + bytes.length after each successful write to resume. Breaking the loop stops further reads.

Optional project_render reverb takes {decay_ms,mix}. A stereo room effect follows echo. Choose 100–5000 whole milliseconds for the nominal 60 dB decay and a wet mix from 0 to 1. The render adds decay_ms after the last echo. Omission or mix 0 bypasses the effect without adding frames.

Optional project_render robot takes {hz,mix}. It applies ring modulation after EQ and filtering. Both channels use the same cosine oscillator at 20–2000 whole Hz, aligned to project frame zero. Set mix from 0 (dry) to 1 (fully modulated). Omit robot to bypass it.

Optional project_render lofi takes {bits,hold_frames}. It rounds each channel to 2–16 bits and holds the stereo pair for 1–48 frames, starting at frame zero of the project. The output remains 48 kHz stereo PCM. Lo-fi follows robot and precedes echo. Omit lofi to bypass it.

Optional project_render echo takes {delay_ms,decay,repeats}. Delay is 1–2000 whole milliseconds, decay is a linear multiplier from 0 to 1, and repeats is 1–8. Each stereo repeat uses the previous gain times decay. The mixdown includes the full delay tail, even after the last clip. Echo follows EQ and filtering, before saturation. Omit echo for unchanged duration.

Optional project_render fx applies three-band EQ and a low-pass or high-pass filter to the stereo mix before final saturation. The processor keeps channel state across blocks. Use the same settings as listening tests below. Omit fx for bypass. The source recordings and saved edit stay unchanged.

For listening tests pass 1–256 existing recording IDs in transitions. Processing settings accept eq_db (three values from −24 to +12) and filter (−1 low-pass through zero bypass to +1 high-pass). Stem changes require separated material and are rejected. Request a and b separately for each trial. The engine randomizes side assignment per trial and applies that mapping to both PCM and votes. Only the final result reveals which settings won. A valid audio read from each side is required before voting. The engine cannot confirm a listener actually played the PCM. To stream successive packets, increment offset by half the number of returned samples until it reaches total.

### Lab effects in DJ Filters

Lab owns the shared 48 kHz processors under crates/engines/lab/dsp. DJ uses those processors with independent per-deck history. Core routes control requests. Audio callbacks do not pass samples through Core. The Lab editor retains finite echo repeats, while the live deck uses feedback. Brake controls DJ playback speed.

Optional project_render auto_tune takes {strength,key?} after EQ and before Robot. Use 0–1 strength and a Camelot key such as 8A. Omit key for chromatic correction. The pitch detector needs 2048 frames of history and targets a single stable pitched source around 75–1000 Hz. It does not separate vocals. Use an isolated vocal track for vocal correction.

The DJ Filters panel can request dj.filters and use the generated FilterMethod in @amp/api/dj. Both low-pass and high-pass are available through set_filter. The shared controls include EQ, Auto-Tune, Robot, Lo-Fi, Echo and Reverb. Flanger and Brake are also available to DJ.

### Android WAV delivery (#74)

Call Tauri `save_lab_wav` on explicit export with
`{ recording, name: "My clip.wav", folder: "downloads", startFrame: 48000, frames: 96000 }`.
Omit both range fields for the whole recording. The two fields count 48 kHz stereo
frames in the source recording. To export a mix with effects, render the project first
and use its resulting recording ID. Use a plain WAV basename with no path separators.
Omitting folder uses system Downloads (Android 10+), or pass the opaque token returned
by `pick_download_folder`. Cancellation of the folder picker should cancel export.
The promise resolves with the actual filename, including any duplicate-name suffix.

The native worker requests up to 64 KiB at a time from the bound Lab add-on and writes
to a fresh document. Mismatched ranges (including an outdated Lab), broken transfers
and failed writes reject the command and trigger deletion of the incomplete document.
The screen should display this failure without retrying as a whole-recording export.
Local Codex handles screen wiring.

### Screen integration names (#74)

Use `recordings_info` instead of browser-only labels on supported Lab versions.
After the user confirms a name, call `rename` with a recording or project ID and the name.
Read the project name from `project_get`. Keep the browser fallback on earlier versions.
See the engine API for recovery behavior. Microphone labels use UTC time, imported songs
use title and artist when available, and new renders use the current project name plus “mix”.
