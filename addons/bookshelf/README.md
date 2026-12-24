# Bookshelf

Use add_folder with an absolute path to scan spoken audio on this computer. Each directory of MP3, WAV, FLAC, OGG or Opus tracks becomes one book. M4A and M4B files are separate books. Audible files are listed as locked. Removing a book forgets the record and keeps all audio files.

The first preview supports private shelf storage, Player playback and resume, chapters, notes and metadata. Synchronization, embedded chapter import and transcription are pending.

## Android

Install the optional Bookshelf APK alongside AMP Verse Full or Lite. Enable Bookshelf in Add-ons and allow playback control. In Android Settings → Apps → AMP Verse Bookshelf → Permissions allow Music and audio (Storage on older devices). AMP Verse also needs its own audio permission to play shared files. Use a local shared folder such as Music or Audiobooks. The app and the service have separate Android storage identities.

The service indexes existing files in place. It has no Internet permission and does not transcribe. Player runs in the host, and saves positions through the signed service connection.
