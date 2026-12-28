# AMP Verse release queue

## Alpha 63

- Split Server request routing, catalog, delivery, collections, administration, ICQ and device connections. Keep the public engine and wire contracts stable.
- Split Downloader provider management, requests and transfer handling. Show Providers & hitlist on Server. Publish only chosen search terms to paired devices. Keep source ZIP review and client-side downloads.
- Use Manager for Settings, Engines, Add-ons, Browse and Updates. Keep the Lab editor visible on desktop and optional on Server. Show loading progress while ICQ connects.
- Remaining integration work includes moving profile ownership from Remote, direct desktop provider submission, and connecting Genius to background Lab jobs. Keep existing Genius Quick Sonic descriptors available on clients without Lab.
- Verify server settings, child permissions, cache isolation, ZIP review, list sync, stem processing and hardware playback before marking each feature tested.

## Alpha 64 — one application, optional hosting

Use the same app core, Manager and capability checks on Lite, desktop, mobile and Server. Server starts with the Server add-on enabled. Keep platform-specific installers, native playback and headless startup where needed.

1. Inventory edition gates in hosts, packaging, manifest, permissions and UI. Drive feature availability from installed and enabled capabilities. Replace the temporary 63 edition checks for Providers and Lab.
2. Keep Remote responsible for device access, authorized playback control, guests and Discord. Keep hosting, accounts, shared data and optional ICQ in Server. Pairing a client must never enable hosting.
3. Preserve profile IDs, grants, pairing keys, databases, media roots, offline files and settings on upgrade. Keep desktop editor preference independent of hosting state.
4. Verify clean installs and upgrades from each edition. Toggle hosting without resetting local playback or losing data. Check that disabling hosting closes listeners, stops background jobs and preserves stored data. Test mobile background playback and headless restart separately.
