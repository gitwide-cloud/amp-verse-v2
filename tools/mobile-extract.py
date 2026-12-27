"""One JSON request on stdin. The signed app supplies all executable logic."""
import json
import os
from pathlib import Path
import sys
from urllib.parse import urlsplit

MAX_BYTES = 512 * 1024 * 1024


def track(item):
    return {"title": (item.get("title") or "")[:128],
            "artist": (item.get("artist") or item.get("uploader") or "")[:128],
            "seconds": item.get("duration"),
            "item": item.get("webpage_url") or item.get("url")}


def request(req, factory):
    verb = req["verb"]
    url = req["url"]
    if verb not in ("inspect", "resolve", "fetch") or urlsplit(url).scheme != "https":
        raise ValueError("Unsupported request")
    preview = verb == "inspect"
    opts = {
        "quiet": True, "no_warnings": True, "cachedir": False,
        "noplaylist": not preview, "extract_flat": "in_playlist" if preview else False,
        "playlistend": 501, "socket_timeout": 18, "retries": 2,
        "format": "bestaudio[acodec^=opus]" if req.get("audio_stream") == "opus" else "bestaudio",
        "max_filesize": MAX_BYTES, "fixup": "never", "nopart": True,
        "continuedl": False, "overwrites": False, "noprogress": True,
        "js_runtimes": {"quickjs": {"path": os.environ["AMP_QJS"]}},
        "remote_components": set(), "allowed_extractors": ["default", "-generic"],
    }
    if verb == "fetch":
        target = Path(req["out"])
        if not target.is_absolute() or target.exists():
            raise ValueError("Invalid staging file")
        opts["outtmpl"] = str(target).replace("%", "%%")

        def bound(state):
            if state.get("downloaded_bytes", 0) > MAX_BYTES:
                raise ValueError("Audio too large")

        opts["progress_hooks"] = [bound]
    with factory(opts) as client:
        data = client.extract_info(url, download=False)
        if "entries" in data:
            if not preview:
                raise ValueError("Select a track")
            items = [track(i) for i in data["entries"] if i]
            if len(items) > 500:
                raise ValueError("Playlist exceeds 500 items")
            return dict(ok=True, kind="playlist", title=data.get("title"), items=items)
        identity = str(data["id"])
        if verb == "fetch":
            if req.get("id") != identity or data.get("vcodec") != "none":
                raise ValueError("Track changed")
            client.process_info(data)
            if not target.is_file() or not 0 < target.stat().st_size <= MAX_BYTES:
                raise ValueError("Incomplete file")
            return {"ok": True}
        row = track(data)
        row["item"] = url
        return dict(row, ok=True, id=identity, kind="song", container=data["ext"])


if __name__ == "__main__":
    from yt_dlp import YoutubeDL
    try:
        print(json.dumps(request(json.load(sys.stdin), YoutubeDL), ensure_ascii=False))
    except Exception:
        print('{"ok":false}')
