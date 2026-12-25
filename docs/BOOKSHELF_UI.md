# Paired Bookshelf handoff (#209)

The existing Bookshelf screen already calls `bookshelf.server_list {}`, plays a selected item with `bookshelf.play {id,from_server:true}`, calls `bookshelf.download {id}` for individual or all visible items, and subscribes to `bookshelf.download`. The server and client both need the updated Bookshelf add-on. Enable **Read your music library** and playback control for the client add-on. Device media permission is separate. Revoking it must prevent catalog, progress and track reads on the server.

## Remaining controls

* **Download series** calls `bookshelf.download_series {"series":"Exact series name"}` after refreshing `server_list`. Use the series string from the server rows. The response is `{"queued":3}` for three new jobs. Already downloading and completed copies are skipped. The client processes one book at a time. Disable the button when no matching items are eligible. Do not use a book ID in place of the series string.
* **Use mobile data for book downloads** reads `bookshelf.settings {}` and its boolean `download_on_mobile_data` (false by default). Write `bookshelf.set_download_on_mobile_data {"on":true}` or `{"on":false}`. Success returns null. The setting applies to downloads, with Wi-Fi checked on the Android host. Streaming uses the active connection.
* **Transfer state** comes from `bookshelf.download {id,state,got,size}`. Byte counts are cumulative for all tracks in the book. States are downloading, failed and done. After a failure or restart, refresh `server_list` and retry via `download {id}`. A matching partial file resumes from its previous length. Refresh the local shelf after completion.
* **Progress and bookmarks** use existing local calls `set_position {id,position}` (seconds), `bookmark {id,at,note}` and `remove_bookmark {id,bookmark}`. Reopening the paired shelf replays pending changes. Positions and bookmark times are device-specific in the server profile. No UI-supplied device ID is used. Bookmark text, transcripts and quotes stay local. A profile switch requires a Core profile change. There is no Bookshelf account-selector method.
* On missing pairing show the pairing hint (null or not_found). Show a permission message for denied and a retry action for a connection error. A book with an offline copy stays playable when its server is unreachable.

## Checks before shipping

The engine fixtures cover interrupted range reads and resumption with a generated WAV, device isolation, stale writes, omitted private notes and out-of-bounds indexes. They do not exercise the APK service, a real network or the display. Check these on a test profile with generated media.

1. Pair, enable Bookshelf on both ends, decline then grant library access, and verify the paired shelf refreshes. Turn off device media access and confirm both new requests and later chunks are denied.
2. Stream across a track boundary and seek both ways. Turn off Wi-Fi, confirm the default download fails, then opt into cellular on a metered test connection and retry.
3. Start a series transfer. Force a process restart during a track, reopen the server shelf and retry. Compare the finished tracks with the originals. Disconnect the server and play the downloaded book across the Android app boundary.
4. Save different positions and bookmarks on two devices, reconnect each, then switch profiles. Check that the other device's notes and progress never appear.
5. Test very large shelves against Android's 512 KiB reply limit. The network uses pages but the existing UI requests a single combined list. Very large lists may still exceed that limit.
