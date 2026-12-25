# Local narration worker protocol

Lab on desktop and server starts one packaged sibling executable named `amp-narrator` (with the Windows executable suffix) per render. No executable is shipped by this change. The voice worker must provide real word alignments. Lab does not infer them from text length. A caller owns the render task, aborts it to cancel, and must retain the returned temporary PCM file until encoding finishes.

The worker receives no document path, output path or inherited environment. The intended worker runs offline and loads its installed voices relative to its executable. It is a trusted native program, without a network sandbox.

## Input and output

For each paragraph Lab writes a little-endian unsigned 32-bit byte count followed by UTF-8 JSON, up to 1 MiB. Voice identifiers contain 1–64 ASCII letters, digits, underscores or hyphens. Speed ranges from 0.75 to 1.5.

`{"voice":"fixture","speed":1.0,"text":"First second","rate":24000}`

For each paragraph return one or more chunks. Start each chunk with a little-endian unsigned 32-bit JSON byte count, then UTF-8 JSON up to 128 KiB.

`{"frames":24000,"words":[{"w":"First","frame":120},{"w":"second","frame":12000}],"last":true}`

Immediately follow each header with exactly `frames * 2` bytes of raw signed little-endian 16-bit mono PCM at 24000 Hz. Flush after every chunk. Each chunk must contain at least one word and between 1 and 480000 frames. Word positions are relative to the start of this chunk and in nondecreasing order. Words must reproduce the paragraph's whitespace-separated tokens, including punctuation. Set `last` on the final chunk for a paragraph. Wait for the next paragraph or EOF. At EOF exit successfully. Reserve stdout for the protocol. Never log text.

Lab inserts 400 ms between paragraphs or 1200 ms between chapters, calculates absolute word and chapter times in seconds from sample counts, and reports progress in normalized characters. A render cannot exceed 24 hours. The output fields `text` and `chapters` are intended for the Bookshelf import sidecar after encoding. Local synthesis, encoder packaging, job persistence and publication are separate steps.

## Windows encoding

Call `amp_lab::m4b::encode(dir, &render, title, author)` on a blocking worker thread. Use a private working directory on the target volume and an ordinary Windows path. Windows MediaTranscoder requires the Windows media components and refuses hidden inputs. The result is a temporary AAC MP4 file with title, optional artist and Nero chapter markers. It uses the .m4a suffix for the system encoder. Publish it without overwriting anything as `<stem>/<stem>.m4b` alongside the matching JSON sidecar. Do not publish either file on failure.

The encoder accepts 1–255 contiguous chapters with UTF-8 titles of 1–255 bytes. Chapter end times are in absolute seconds and must match the render's frame count. These limits are checked before encoding. The encoder does not create a cover, register the book or manage cancellation.

## Windows standalone integration test

Build both standalone programs with `cargo build --locked -p amp-package-lab -p amp-package-bookshelf --bins`. Set `AMP_TEST_BIN_DIR` to their output directory and `AMP_TEST_VOICE_DIR` to the trusted, locally staged voice directory holding the worker, lexicon, voice, model and runtime. Run `cargo test --locked -p amp-addons --lib standalone_made_book -- --ignored`. This launches both real programs in temporary profiles, exercises the Bookshelf grant through Core and checks private registration and transcript search using a generated document.

Lab starts with the same restricted environment as every add-on. On Windows, before starting its threads it derives SystemRoot and windir from GetWindowsDirectoryW so Windows can locate registered AAC components. It never inherits host environment values for those paths.
