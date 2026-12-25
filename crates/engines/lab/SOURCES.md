From gitwide-cloud/amp-verse at 0312c7751c4af41de83697e278581619bbdf7c0e
- crates/amp-core/src/lab_processing.rs → src/processing.rs
- crates/amp-core/src/stem_mix.rs → src/stem_mix.rs (gains and changed)
- apps/amp-player/src/lab_recorder.rs → src/lib.rs (wav_has_audio)

- Windows audiobook output uses the system Media Foundation AAC encoder via Windows.Media.Transcoding and the windows crate (MIT OR Apache-2.0). No encoder binaries or third-party audio are bundled. The profile requests mono AAC at 48 kHz and 64 kb/s. Chapter verification uses the shared Bookshelf Nero chapter parser.

## Local narration documents (#145)

Desktop and server callers use `document::extract(&absolute_path, skip_notes)` on a blocking worker for a selected local book. Pass the returned text into `narration::plan` with the same skip setting. Keep the Bookshelf and user-selected-file checks at the entry point. This parser does not authorize paths. Android excludes it.

New code uses [lopdf](https://docs.rs/lopdf/0.48.0/lopdf/) for PDF text operators, zip and roxmltree for EPUB and DOCX. TXT and Markdown require UTF-8. Page counts mean PDF pages, distinct linear spine files for EPUB, explicit page breaks plus one for DOCX, or one for plain text. No external references are fetched. Archives stay in memory. The limits are 128 MiB per source, 8 MiB of output, 32 MiB of unpacked XML, and 4096 PDF pages.

PDF headings, spacing and repeated edge detection are heuristic. Complex columns, transformed layouts and mixed scans can lose text. For a wholly scanned PDF, the optional local Tesseract executable in a standard system installation runs on one JPEG image per page, with a five-minute total timeout. A scan is limited to 16 MiB of JPEG data, 8192 pixels per axis and 24 million pixels. Lab checks the declared size against the decoded JPEG and passes a regenerated grayscale PNG to Tesseract. The total scan limit is 1.5 billion pixels per book. The OCR worker stops on timeout or excessive output. Other scan encodings and composite images still need a page renderer. OCR output is plain text without font information. No OCR engine or book content is bundled.

## Desktop narration (#145)

The official x64 Lab package builds the local amp-narrator helper from tools/narrator/main.cpp. Only the build fetches assets. URLs, versions and SHA-256 digests are in tools/narrator/assets.json. During use no network service, document paths or audio files are sent to the worker. It gets one paragraph at a time on stdin, with fixed voice ID, rate and speed. Audio and word offsets return via stdout. No model or helper binaries are checked in.

- [Kokoro-82M](https://huggingface.co/hexgrad/Kokoro-82M) and [Heart (af_heart)](https://huggingface.co/hexgrad/Kokoro-82M/blob/main/VOICES.md), American English. The [ONNX conversion, tokenizer and voice tensor](https://huggingface.co/onnx-community/Kokoro-82M-v1.0-ONNX/tree/1939ad2a8e416c0acfeecc08a694d14ef25f2231) are distributed under Apache-2.0. The voice tensor is 522,240 bytes. The shared quantized model is 92,361,116 bytes. The packaged graph exposes the encoder's duration vector as an extra output. No weights change. Timing comes from cumulative model predictions at 600 samples per token-duration unit. It is approximate, especially near pauses.
- [Misaki US gold](https://github.com/hexgrad/misaki/tree/fba1236595f2d2bf21d414ba6e57d25256afada3), Apache-2.0. The package contains an English token dictionary derived from default pronunciations. Unknown English words are spelled out. Context-dependent homographs and non-ASCII spellings can sound incorrect. No eSpeak or Piper code is linked.
- [ONNX Runtime 1.22.1](https://github.com/microsoft/onnxruntime/tree/v1.22.1), MIT. Only the native CPU runtime from the pinned wheel ships, together with its license and third-party notices. No Python runtime is needed. [nlohmann/json 3.12.0](https://github.com/nlohmann/json/tree/v3.12.0) is MIT.
- Preview uses bundled [libopus 1.6.1](https://opus-codec.org/) (BSD-3-Clause), [opusic-sys 0.7.9](https://crates.io/crates/opusic-sys/0.7.9) (BSD-3-Clause) and [opus 0.4.0](https://crates.io/crates/opus/0.4.0) (MIT option). License texts are under LICENSES in the Lab package. Ogg pages are written by Lab.
- Release packaging runs a synthetic speech check in the staged directory. Android, optional voice downloads, Piper and community test ZIPs do not bundle the worker.

### Linux x64 packaging

The build uses CMake 3.20+, a C++17 compiler and unzip. No Python interpreter is needed for playback or narration. The pinned manylinux x64 wheel supplies only the CPU runtime. Its ELF dependencies are glibc (including libdl, librt, libpthread, libm and the loader), libgcc_s and libstdc++. The wheel targets glibc 2.28 or newer. The Lab binary and native helper may require newer system libraries based on the release runner. No GPU provider or Python extension is loaded.

The add-on workflow verifies the official archive before it runs the synthetic fixture. It checks both compressed and expanded sizes against 512 MiB, prints measured sizes, verifies license notices and asset digests, then tests the packaged helper in a temporary directory at both speed limits. The Linux archive test checks the file mode on installation. A missing worker, incomplete text response or silent PCM prevents publication.

### Optional OCR installation

The standalone process has no inherited search path. On Windows, Lab checks the machine-wide Program Files and Program Files (x86) directories for a Tesseract-OCR installation, skipping reparse points. On Linux and macOS it checks the system and local bin directories under /usr and /usr/local. macOS also checks /opt/homebrew/bin. The tool must resolve within its installation prefix and be executable. Configuring a shell alias or installing a binary alongside a book or add-on does not enable OCR.

Each job uses a separate temporary directory in the add-on data folder. The OCR child receives only the job’s temporary paths, one OpenMP thread limit and, on Windows, the operating system directory. The temporary files are removed when the job returns, including normal error exits. No shell or inherited PATH is used.

### Optional local voice

[Michael, American English](https://huggingface.co/onnx-community/Kokoro-82M-v1.0-ONNX/blob/1939ad2a8e416c0acfeecc08a694d14ef25f2231/voices/am_michael.bin) comes from the same Apache-2.0 Kokoro-82M v1 distribution as Heart. Only user-selected data is imported. The package does not include this voice. SHA-256 is 1d1f21dd8da39c30705cd4c75d039d265e9bc4a2a93ed09bc9e1b1225eb95ba1, length 522240 bytes. The bundled worker receives verified style data over standard input and accepts no custom executable, model, or voice paths.
