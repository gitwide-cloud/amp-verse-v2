# Output provenance

Source is gitwide-cloud/amp-verse, commit 0312c7751c4af41de83697e278581619bbdf7c0e.

- apps/amp-player/src/mixer.rs supplies the CPAL output name lookup, default and selected device opening, sample format dispatch, stream startup and mono/stereo channel routing.
- apps/amp-player/src/audio_output.rs delegated device enumeration to the mixer. Its egui selector and local database are replaced by API selection and Core settings.
- apps/amp-player/src/playback_owner.rs and apps/amp-player/src/output_admission.rs govern handover to DJ and station receivers. In Phase C only Player owns the output. Dropping its stream stops rendering. DJ and station lease arbitration remains for their integration phases.

The paced null sink and conversion from 48 kHz stereo to the output clock are new. Tests never open physical devices.
