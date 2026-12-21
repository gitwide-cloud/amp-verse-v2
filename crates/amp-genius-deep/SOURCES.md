# Deep analysis sources

From gitwide-cloud/amp-verse at 0312c7751c4af41de83697e278581619bbdf7c0e (MIT), including tests:

- crates/amp-core/src/analysis_chroma.rs → src/analysis_chroma.rs
- crates/amp-core/src/analysis_keys.rs → src/analysis_keys.rs
- crates/amp-core/src/analysis_key_windows.rs → src/analysis_key_windows.rs

The shared amp-library-data crate supplies v1's energy_profile, functional_sections,
edm_sections and hype_sections. Deep supplies its own spectral flux tracker, local
checkerboard novelty, vocal heuristic, relative bar energy, section candidates,
sound matching and weighted mix candidate ranking. The heuristic labels and
vocal estimate need listening evaluation. There is no external worker or model.

Deep assumes four beats per bar. It bounds decoded mono audio at one hour and
runs one cancellable job at a time. The caller polls analyze with the same ID
until the pending response is replaced by a result. The caller owns scheduling
and writing preparation data.

Run cargo bench -p amp-genius-deep --bench deep for the four-minute generated
stereo WAV benchmark. It includes decoding and analysis through FakeCore.

