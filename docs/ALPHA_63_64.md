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

## Alpha 64 ICQ server invitations

- Use ICQ for Circle coordination in place of Discord. Leave Discord playback controls alone. Keep Partner and Circle invitations distinct. Relay the invitation through ICQ and let the two servers complete enrollment after approval. Never send server credentials to a client.
- Forward requests to the receiving Super Admin. A direct recipient with that role can accept immediately. Verify the current role at acceptance. Bind each single-use request to both servers, mode and expiry. Reject replay and revocation.
- Keep server accounts, contacts, topics, threads and caches separate when switching. Partner users can request a cross-server contact or invite a person to join separately. Preserve parental approval. Circles exchange permitted metadata only.
- Topic access grants viewing and posting together. Threads inherit topic access. Default public access includes all paired profiles.
- Test with two servers, ordinary and owner profiles, expired invites, offline delivery, server switching and denied media requests. See AMP-ICQ-preview/Partner.html and Boards.html.
- Each Circle has a shared board where every active member can read and post. Scope it to that Circle across participating servers. Offer private chats and peer-to-peer transfers of explicitly selected files between approved contacts. Preserve child approvals. Recheck membership on access and stop new access on removal. This is separate from metadata-only library sync.
- Circle admins can publish explicitly selected server directories to a Circle, read-only with existing server folder permissions. Optional private My shared folder sync defaults off. Verify ownership on both linked accounts, preserve independent access lists and quotas, and never grant Circle access through sync.
- Super Admin manages levels and personal storage per profile. Basic gets P2P, Elevated adds 250 MB by default, Admin adds directory management. Owner remains bound to installer. Allow disabling personal storage or increasing quota. Disable access and sync without deleting files. Preserve child approvals. Verify limits server-side on writes and sync.
