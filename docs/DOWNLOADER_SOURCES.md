# Build a Downloader source

A **source** (a "provider" in the code) is a small program that Downloader runs to find and fetch music from one website or service. AMP Verse ships none. You add the ones you choose and trust.

Only build or install sources for music you have the right to download: your own uploads, purchases that come DRM-free, Creative Commons or public-domain catalogs, or a service whose terms allow it. AMP Verse doesn't remove DRM, and a source must not try to.

This guide is everything a person, or an AI like Claude or Gemini, needs to write one. You can paste this whole file into an AI chat and ask: "Write an AMP Verse Downloader source for <site>, following this guide."

## Where a source can run

On Windows or Linux, select **Add source → Import a source** and choose a folder or ZIP. A successful inspection verifies package structure. It does not prove that a provider works or that its runtime is installed. Python providers need Python 3 bundled with the add-on or configured by the host. Installing Python in your usual shell may have no effect on the isolated add-on process.

## Audio output

Return the real container from `resolve` and write the matching audio bytes in `fetch`. Downloader handles conversion locally. The output choices are Original, MP3, Opus and FLAC. Existing M4A settings remain compatible. The input stream preference is independent of the output format.

Original preserves the source bytes. FLAC preserves an existing FLAC download unchanged. For other formats, Downloader encodes the decoded 48 kHz stereo signal as 24-bit FLAC. This can increase file size and cannot recover detail lost in a compressed source. Choose Original to keep an existing sample rate, channel layout and tags.

## Android and paired clients

Install sources in Downloader on the desktop or server that hosts your library. A paired phone receives the portable definitions on sync. After installing or enabling Downloader, use Remote → Sync to refresh them. Share an HTTPS link to AMP Verse or paste it in Downloader, check the preview and select the tracks. Downloads run on the phone and need internet access to the source. No desktop program runs on the phone.

**Prompt for AI builders**

> Deliver a desktop or server provider package with provider.json and README.md. Declare exact HTTPS hosts and path prefixes. Use a supported Python fetch operation for automatic mobile rules or supply mobile.json with the same name for a supported mobile route. Document a permitted test track and playlist, include tests for a wrong host, and state any unsupported mobile features. Never ship credentials, cookies or executable code in mobile.json.

A direct provider uses the same portable manifest as provider.json and needs no companion. For a desktop program, put this companion at the root of the ZIP, replacing the example values.

```json
{
  "name": "Example",
  "amp_runtime": "extractor",
  "hosts": ["music.example.org","tracks.example.org"],
  "path_prefixes": ["/playlist/", "/song/"]
}
```

- Use `extractor` for pages supported by the bundled yt-dlp engine with an audio-only format. Include the hosts and prefixes of playlist entries as well as the playlist itself. Test the exact links. A desktop script, custom login, private API or video-only stream does not automatically become portable.
- Use `direct` for links pointing to actual audio files. An empty prefix list allows all paths on the listed hosts. Up to 32 lowercase hosts and 32 prefixes are allowed. Do not use wildcard hosts, commands, keys, cookies, file paths or custom arguments.
- Only the name, runtime, hosts and prefixes sync. The mobile recipe selects a built-in implementation. Changing it requires installing the updated package on the host and syncing again. Removing a source on the host removes its synced copy at the next successful refresh.
- The host reads the Python syntax without running the script during conversion. It recognizes a simple `if req["verb"] == "fetch"` branch that uses `urllib.request.urlretrieve(req["url"], req["out"])` or a yt-dlp `YoutubeDL` context calling `client.download([req["url"]])` for audio. The host uses the manifest's exact hosts and prefixes. For extractor rules only, it expands declared wildcards to www, m and music subdomains.
- Check mobile compatibility in the import preview. Custom authentication, URL rewriting and postprocessing stay on the host. An explicit mobile.json takes precedence if you have an independent public route. Android receives versioned rules and downloads locally. Use Refresh sources after changing a package. Cached rules work offline from the server while the source is reachable.


## What a source is on disk

One folder:

```
my-source/
  provider.json      the manifest (required)
  provider.py        your code (for a Python source)
  README.md          what it does, which site, any limits (recommended)
```

### provider.json

```json
{
  "name": "Direct link",
  "description": "Downloads an audio file from a direct HTTPS link.",
  "hosts": ["*"],
  "path_prefixes": [],
  "run": ["python", "provider.py"],
  "amp_runtime": "python",
  "timeout_secs": 180
}
```

| Field | Meaning |
|---|---|
| `name` | Shown as the source's chip in Downloader. Keep it short. |
| `description` | One line shown in Add source. |
| `hosts` | Which links this source handles. Exact hosts (`music.example.com`), wildcards (`*.example.com`), or `*` for any. Downloader only sends `http`/`https` links. |
| `path_prefixes` | Optional. If set, the link's path must start with one of these (e.g. `"/track/"`). |
| `run` | The program to start, relative to the folder. With `amp_runtime: "python"`, the second item is your `.py` file and the desktop add-on needs a compatible Python runtime to run it. Without it, the first item is an executable inside the folder (`run.exe` on Windows; `.exe` is added if missing). |
| `amp_runtime` | `"python"` to request Python 3. Leave it out for a compiled program. |
| `timeout_secs` | Longest one request may take. Default 180. |

## How Downloader talks to your source

For every request, Downloader **starts your program once**, writes **one JSON object to its stdin**, and reads **one JSON object from its stdout**. Then your program exits.

- Every answer must include `"ok": true`. Anything else (or a non-zero exit code) counts as "Provider declined the request."
- Write your answer as one line of JSON to stdout, nothing else. Use stderr for your own debug text (at most 64 KB; it isn't shown to the user).
- stdout may be at most 1 MB.
- Your program starts in its own folder with a **clean environment**: only `SystemRoot`, `TEMP`, `TMP`, `LANG` and `SSL_CERT_FILE` are passed through. Don't rely on other variables or a user profile.
- Your program does its own networking. Downloader never gives it cookies, passwords or the user's files.

### The verbs

Each request has a `"verb"`. Implement the ones your site supports. Answer an unknown verb with `{"ok": false}`.

#### `ping`
```json
{"verb": "ping"}
```
Answer `{"ok": true}`. Used to check the source starts.

#### `search` (optional: typing a song name)
```json
{"verb": "search", "query": "artist - song"}
```
```json
{"ok": true, "items": [{"url": "https://…", "title": "Song · Artist"}]}
```
Up to 100 items. Only `https://` and `http://` links are kept.

#### `inspect` (pasting a link: what is it?)
```json
{"verb": "inspect", "url": "https://…"}
```
A single song:
```json
{"ok": true, "kind": "song", "title": "Song", "artist": "Artist", "quality": "320 kbps MP3", "duration": 215.4}
```
A playlist or album:
```json
{"ok": true, "kind": "playlist", "title": "Playlist name", "artist": "Owner",
 "items": [{"title": "Song", "artist": "Artist", "url": "https://…", "available": true, "quality": "FLAC", "duration": 201.0}]}
```
Optional artwork: `"artwork": {"mime": "image/jpeg", "bytes": [255, 216, …]}` (PNG or JPEG, at most 48 KB).

#### `list` (the songs in a playlist link, without downloading)
```json
{"verb": "list", "url": "https://…"}
```
```json
{"ok": true, "items": [{"title": "Song", "artist": "Artist", "url": "https://…", "available": true, "version": "Radio edit", "quality": "", "duration": 180.0}]}
```
At most 1,000 tracks. Mark tracks you can't get with `"available": false` (their `url` may be empty). Titles are cut to 128 characters, artists to 64.

#### `resolve` (before a download: what will we get?)
```json
{"verb": "resolve", "url": "https://…"}
```
```json
{"ok": true, "id": "a-stable-id", "title": "Song", "artist": "Artist", "container": "mp3"}
```
`id` must be stable for the same song (Downloader uses it to avoid duplicates). `container` is the file type you'll write: `mp3`, `m4a`, `flac`, `ogg`, `opus`, `wav`.

#### `fetch` (download the audio)
```json
{"verb": "fetch", "url": "https://…", "id": "a-stable-id", "out": "C:\\…\\file.mp3"}
```
Write the audio to exactly the path in `out` (it's inside AMP Verse's own folder), then answer `{"ok": true}`. Don't write anywhere else. An empty file counts as a failure.

## A complete example: direct links

This source downloads a file from a direct HTTPS link to an audio file you're allowed to download (for example, a link from Bandcamp's download page after you bought an album, or a public-domain recording).

`provider.py`:

```python
import json, sys, os, hashlib, urllib.request, urllib.parse

AUDIO = {"mp3", "m4a", "flac", "ogg", "opus", "wav"}

def ext_of(url):
    path = urllib.parse.urlparse(url).path
    ext = os.path.splitext(path)[1].lstrip(".").lower()
    return ext if ext in AUDIO else None

def title_of(url):
    name = os.path.basename(urllib.parse.urlparse(url).path)
    return urllib.parse.unquote(os.path.splitext(name)[0]) or "Untitled"

def answer(obj):
    sys.stdout.write(json.dumps(obj))
    sys.stdout.flush()

def main():
    req = json.loads(sys.stdin.read() or "{}")
    verb, url = req.get("verb"), req.get("url", "")
    if verb == "ping":
        return answer({"ok": True})
    if verb in ("inspect", "resolve") and ext_of(url):
        if verb == "inspect":
            return answer({"ok": True, "kind": "song", "title": title_of(url), "artist": "", "quality": ext_of(url).upper()})
        return answer({"ok": True, "id": hashlib.sha256(url.encode()).hexdigest()[:32],
                       "title": title_of(url), "container": ext_of(url)})
    if verb == "fetch" and ext_of(url):
        request = urllib.request.Request(url, headers={"User-Agent": "AMP-Verse-direct-link/1"})
        with urllib.request.urlopen(request, timeout=60) as r, open(req["out"], "wb") as f:
            while chunk := r.read(1 << 16):
                f.write(chunk)
        return answer({"ok": True})
    answer({"ok": False})

if __name__ == "__main__":
    try:
        main()
    except Exception as e:
        print(e, file=sys.stderr)
        answer({"ok": False})
```

## Test it before you add it

From the source's folder, with any Python 3:

```
echo {"verb":"ping"} | python provider.py
echo {"verb":"inspect","url":"https://example.org/song.mp3"} | python provider.py
```

Each line should print one JSON object with `"ok": true`.

## Add it to AMP Verse

Downloader › **Add source** › **Import a source…**, then pick the folder (or a `.zip` of it). AMP Verse shows the name, the sites it handles and that it runs as a program on this computer, and asks before adding it.

## Rules a source must follow

- Run only on request, then exit. No background processes, no auto-start, no updates of itself.
- Network only to the sites in `hosts` (plus their own CDNs for the audio).
- Write only the `out` file. Don't read or change the user's files.
- Never ask for, store or print a password. If a site needs an account, say so in your README and leave the source out until the site offers a proper token or API.
- No DRM removal, no bypassing a paywall or a site's limits.

## Safety for people installing sources

A source is a program. It runs with **your** permissions on this computer and can do anything you can. AMP Verse limits what it's given (a clean environment, its own folder, one output file), but it doesn't sandbox it. Install sources only from people you trust, or read the code first.

## Reviewing an import

Call `downloader.inspect_source {path}` with an absolute folder or ZIP path. The response contains name, description, hosts, runtime (python or program), files and size in bytes. After approval call `downloader.add_source {path}` with the same path to install exactly the bytes reviewed. Both methods are local only, allow 30 seconds and return the same review. Neither starts the program. A new inspection replaces the previous review. Duplicate providers are refused.

Include provider.json at the root or in a single enclosing folder. Use at most 50 MiB compressed and expanded, 200 files (1,024 total entries including folders), a 64 KiB manifest and 16 levels of printable ASCII relative paths up to 240 bytes. Exclude device names, links, special files, tildes and Windows reserved characters. Use up to 40 ASCII letters, digits, spaces, hyphens or underscores for the provider name. The check rejects duplicate provider names. After reviewing the source, select Add without editing the files. If the source changes, check it again. Selecting Add runs the reviewed program once with your account permissions. Trust its publisher and read its code first. The ping must return an object containing `ok: true` within eight seconds. Leave the package files unchanged during ping. A failed check leaves the source uninstalled. Removing an imported source keeps the original folder or ZIP and downloaded music.
