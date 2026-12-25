# Device testing and editor handoff

## Playback and playlists
Keep Play as one direct action in the playlist menu and on the main button. Offer separate Send to DJ, Send to Lab, Send to Partner and Visibility actions only when supported. No destination dialog on Play. Only show partner servers accepting playlists. Before confirmation, show matching files, missing files, skipped items and transfer size. Recheck grants on transfer. Playlist access never overrides a song's own visibility.

Switching screens must leave transport alone. Switching playback saves position and queue by owner on this device. Resume explicitly. Keep DJ decks independent. Never publish private paths or local playback memory.

## Lab
Use a multitrack DAW timeline. Make short clips for notifications, ringtones and sampler pads, and long edits and mashups. Browse the full Library and take a playlist as input. Importing a list must not run separation. Explicitly preparing one song or a chosen list creates reusable vocals, drums, bass and melody in Lab. DJ can use saved stems when available. Ordinary DJ separation stays in memory. Analysis never prepares or stores stems. Show disk estimate, progress and cancellation before bulk storage.

## Bookshelf
An authorized media device browses and streams the server catalog. Offline selection covers a book, audiobook or entire series. Each device starts with a separate profile. Completion on one profile must not mark another profile played. Book details show who finished on which device. Desktop can explicitly resume from a phone profile. Keep notes private. A final .download suffix may hide valid audio. Probe the real file without renaming it, prefer the clean sibling and report unreadable entries.

## Device evidence before Alpha 42
Pixel 7 upgraded in place from Alpha 40 to 41. Background27 advanced and paused at 13 seconds. Library showed OfficeComp and 19,965 songs. OfficeComp reported 19,963 songs and two connected devices. The playlist creation menu showed Playlist, Smart playlist and Crate. Pixel TLS probes reached 18791 and 18793 on LAN. Pedro reported VPN pairing unsuccessful. No successful VPN pairing or internet invitation test yet.

See DOWNLOADER_DELIVERY.md for source import, custom destinations and Android server analysis. These are acceptance requirements, not a list of shipped features.
