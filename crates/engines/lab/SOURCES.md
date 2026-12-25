From gitwide-cloud/amp-verse at 0312c7751c4af41de83697e278581619bbdf7c0e
- crates/amp-core/src/lab_processing.rs → src/processing.rs
- crates/amp-core/src/stem_mix.rs → src/stem_mix.rs (gains and changed)
- apps/amp-player/src/lab_recorder.rs → src/lib.rs (wav_has_audio)

- Windows audiobook output uses the system Media Foundation AAC encoder via Windows.Media.Transcoding and the windows crate (MIT OR Apache-2.0). No encoder binaries or third-party audio are bundled. The profile requests mono AAC at 48 kHz and 64 kb/s. Chapter verification uses the shared Bookshelf Nero chapter parser.

## Local narration documents (#145)

Desktop and server callers use `document::extract(&absolute_path, skip_notes)` on a blocking worker for a selected local book. Pass the returned text into `narration::plan` with the same skip setting. Keep the Bookshelf and user-selected-file checks at the entry point. This parser does not authorize paths. Android excludes it.

New code uses [lopdf](https://docs.rs/lopdf/0.48.0/lopdf/) for PDF text operators, zip and roxmltree for EPUB and DOCX. TXT and Markdown require UTF-8. Page counts mean PDF pages, distinct linear spine files for EPUB, explicit page breaks plus one for DOCX, or one for plain text. No external references are fetched. Archives stay in memory. The limits are 128 MiB per source, 8 MiB of output, 32 MiB of unpacked XML, and 4096 PDF pages.

PDF headings, spacing and repeated edge detection are heuristic. Complex columns, transformed layouts and mixed scans can lose text. For a wholly scanned PDF, the optional local Tesseract executable on PATH runs on one JPEG image per page, with a five-minute total timeout. Other scan encodings and composite images still need a page renderer. OCR output is plain text without font information. No OCR engine or book content is bundled.
