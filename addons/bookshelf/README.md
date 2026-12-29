# Bookshelf

Use add_folder with an absolute path to scan spoken audio on this computer. Each directory of MP3, WAV, FLAC, OGG or Opus tracks becomes one book. M4A and M4B files are separate books. Audible files are listed as locked. Removing a book forgets the record and keeps all audio files.

The first preview supports private shelf storage, Player playback and resume, chapters, notes and metadata. Synchronization, embedded chapter import and transcription are pending.

## Android

Install the optional Bookshelf APK alongside AMP Verse Full or Lite. Enable Bookshelf in Add-ons and allow playback control. In Android Settings → Apps → AMP Verse Bookshelf → Permissions allow Music and audio (Storage on older devices). AMP Verse also needs its own audio permission to play shared files. Use a local shared folder such as Music or Audiobooks. The app and the service have separate Android storage identities.

The service indexes existing files in place. It has no Internet permission and does not transcribe. Player runs in the host, and saves positions through the signed service connection.

## Timed transcripts

Use set_transcript with a book id and segments of up to 20 seconds each. Each segment has start, end and text, and may include words with t and w fields. All times are seconds on the original book timeline. Replacing the transcript refreshes quotes and the search index. Use transcript with id and optional from/to. A non-null next is the inclusive from time for the following page.

This interface accepts prepared data. It does not run speech recognition. The engine stores its transcript cache under transcripts in the private profile and removes those files when the book is forgotten.

## Local transcription worker for desktop and server

The transcribe method takes a book id. It returns a job id. Use jobs, job and cancel to inspect or cancel work. The job event reports progress in source seconds. Four-minute checkpoints let an interrupted run continue. Removing a book removes its jobs. Temporary audio stays inside the private profile.

A transcription-enabled build needs the verified whisper.cpp executable in assets/whisper-cli (whisper-cli.exe on Windows) and approved model weights in the engine data directory under models/ggml-<model>.bin. The model setting accepts base.en, small.en, medium and large-v3-turbo. Bookshelf can also use the verified speech worker and base.en model shipped by an enabled Lab add-on. Restart Bookshelf after installing or updating Lab. Existing local worker and model overrides take precedence. Missing components return not_installed before queuing. Android excludes this worker.

## Skipped books

When a catalog record cannot be read, the other books remain available. Look for Bookshelf-skipped.txt in the Bookshelf engine data folder. On Windows Server this is %APPDATA%\AMP Verse v2 Server\addons\bookshelf\data\engines\bookshelf. The report identifies affected records using the available title, file name and ID. Keep your database and original files. Skipping a record does not erase it or repair its metadata.
